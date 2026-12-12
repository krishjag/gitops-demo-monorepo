use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug)]
struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(error: rusqlite::Error) -> Self {
        eprintln!(
            "{}",
            serde_json::json!({"event": "database-error", "message": error.to_string()})
        );
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Database operation failed".into(),
        )
    }
}

fn bad(message: &str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into())
}

fn conflict(message: &str) -> ApiError {
    ApiError(StatusCode::CONFLICT, message.into())
}

#[derive(Clone)]
struct AppState {
    db: Arc<Mutex<Connection>>,
    token: String,
    client: reqwest::Client,
    catalog: String,
    orders: String,
}

impl AppState {
    fn connection(&self) -> ApiResult<MutexGuard<'_, Connection>> {
        self.db.lock().map_err(|error| {
            eprintln!("database-lock-error: {error}");
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Database unavailable".into(),
            )
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Product {
    id: String,
    sku: String,
    name: String,
    category: String,
    description: String,
    price_cents: i64,
    currency: String,
}

impl Product {
    fn validate(&self) -> ApiResult<()> {
        if self.id.is_empty()
            || self.id.len() > 80
            || self.sku.trim().is_empty()
            || self.sku.len() > 80
            || self.name.trim().is_empty()
            || self.name.len() > 160
            || self.category.trim().is_empty()
            || self.category.len() > 80
            || self.description.len() > 1000
            || !(1..=10_000_000).contains(&self.price_cents)
            || self.currency != "USD"
        {
            return Err(bad(
                "Product requires a name, SKU, category, USD price of 1..10000000 cents and bounded text",
            ));
        }
        Ok(())
    }
}

#[derive(Default, Deserialize)]
struct Search {
    q: Option<String>,
}

fn products_from_db(state: &AppState, search: &str) -> ApiResult<Vec<Product>> {
    let db = state.connection()?;
    let mut statement = db.prepare(
        "SELECT id,sku,name,category,description,price_cents,currency FROM products
         WHERE instr(lower(name || ' ' || sku || ' ' || category || ' ' || description), lower(?1)) > 0
         ORDER BY name",
    )?;
    let rows = statement.query_map([search], |row| {
        Ok(Product {
            id: row.get(0)?,
            sku: row.get(1)?,
            name: row.get(2)?,
            category: row.get(3)?,
            description: row.get(4)?,
            price_cents: row.get(5)?,
            currency: row.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

async fn products(
    State(state): State<AppState>,
    Query(search): Query<Search>,
) -> ApiResult<Json<Vec<Product>>> {
    let query = search.q.unwrap_or_default();
    if query.len() > 160 {
        return Err(bad("Search query is too long"));
    }
    Ok(Json(products_from_db(&state, query.trim())?))
}

fn authorize(state: &AppState, headers: &HeaderMap) -> ApiResult<()> {
    let supplied = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !bool::from(supplied.as_bytes().ct_eq(state.token.as_bytes())) {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "A valid back-office token is required".into(),
        ));
    }
    Ok(())
}

async fn edit_product(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(product): Json<Product>,
) -> ApiResult<Json<Product>> {
    authorize(&state, &headers)?;
    product.validate()?;
    if product.id != id {
        return Err(bad("Product ID cannot be changed"));
    }
    let updated = state.connection()?.execute(
        "UPDATE products SET sku=?1,name=?2,category=?3,description=?4,price_cents=?5,currency=?6 WHERE id=?7",
        params![product.sku, product.name, product.category, product.description, product.price_cents, product.currency, id],
    )?;
    if updated == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "Product not found".into()));
    }
    Ok(Json(product))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Item {
    product_id: String,
    quantity: i64,
}

#[derive(Deserialize, Serialize)]
struct CartUpdate {
    version: i64,
    items: Vec<Item>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct CartLine {
    product: Product,
    quantity: i64,
    line_total_cents: i64,
}

#[derive(Debug, Deserialize, Serialize)]
struct Cart {
    id: String,
    version: i64,
    items: Vec<CartLine>,
    total_cents: i64,
    currency: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Order {
    id: String,
    cart_id: String,
    items: Vec<CartLine>,
    total_cents: i64,
    currency: String,
    created_at: u64,
    status: String,
}

#[derive(Deserialize, Serialize)]
struct Checkout {
    version: i64,
    idempotency_key: String,
}

fn validate_id(id: &str) -> ApiResult<()> {
    Uuid::parse_str(id).map_err(|_| bad("Cart, order and idempotency IDs must be UUIDs"))?;
    Ok(())
}

fn read_cart(state: &AppState, id: &str) -> ApiResult<(i64, Vec<Item>)> {
    validate_id(id)?;
    let db = state.connection()?;
    let version = db
        .query_row("SELECT version FROM carts WHERE id=?1", [id], |r| r.get(0))
        .optional()?
        .unwrap_or(0);
    let mut stmt = db.prepare(
        "SELECT product_id,quantity FROM cart_items WHERE cart_id=?1 ORDER BY product_id",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok(Item {
            product_id: r.get(0)?,
            quantity: r.get(1)?,
        })
    })?;
    Ok((version, rows.collect::<Result<Vec<_>, _>>()?))
}

async fn catalog_products(state: &AppState) -> ApiResult<Vec<Product>> {
    let response = state
        .client
        .get(format!("{}/api/catalog/products", state.catalog))
        .send()
        .await
        .map_err(upstream)?;
    if !response.status().is_success() {
        eprintln!("catalog-upstream-status: {}", response.status());
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Catalog is unavailable".into(),
        ));
    }
    response.json().await.map_err(upstream)
}

fn upstream(error: reqwest::Error) -> ApiError {
    eprintln!("upstream-error: {error}");
    ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "Domain service is unavailable".into(),
    )
}

fn priced_cart(id: &str, version: i64, items: &[Item], products: &[Product]) -> ApiResult<Cart> {
    let mut lines = Vec::new();
    for item in items {
        let product = products
            .iter()
            .find(|p| p.id == item.product_id)
            .ok_or_else(|| conflict("A cart product is no longer available; refresh the cart"))?;
        lines.push(CartLine {
            product: product.clone(),
            quantity: item.quantity,
            line_total_cents: product.price_cents * item.quantity,
        });
    }
    Ok(Cart {
        id: id.into(),
        version,
        total_cents: lines.iter().map(|l| l.line_total_cents).sum(),
        currency: "USD".into(),
        items: lines,
    })
}

async fn get_cart(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Cart>> {
    let (version, items) = read_cart(&state, &id)?;
    let products = catalog_products(&state).await?;
    Ok(Json(priced_cart(&id, version, &items, &products)?))
}

async fn update_cart(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(update): Json<CartUpdate>,
) -> ApiResult<Json<Cart>> {
    validate_id(&id)?;
    if !(0..i64::MAX).contains(&update.version) || update.items.len() > 20 {
        return Err(bad(
            "Cart must contain at most 20 distinct products and a valid version",
        ));
    }
    let mut ids = HashSet::new();
    for item in &update.items {
        if !(1..=99).contains(&item.quantity) || !ids.insert(&item.product_id) {
            return Err(bad("Each cart product must be unique with quantity 1..99"));
        }
    }
    let products = catalog_products(&state).await?;
    let cart = priced_cart(&id, update.version + 1, &update.items, &products)?;
    let mut db = state.connection()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT OR IGNORE INTO carts(id,version) VALUES(?1,0)",
        [&id],
    )?;
    let version: i64 =
        tx.query_row("SELECT version FROM carts WHERE id=?1", [&id], |r| r.get(0))?;
    if version != update.version {
        return Err(conflict("Cart changed; reload before saving"));
    }
    tx.execute("DELETE FROM cart_items WHERE cart_id=?1", [&id])?;
    for item in update.items {
        tx.execute(
            "INSERT INTO cart_items(cart_id,product_id,quantity) VALUES(?1,?2,?3)",
            params![id, item.product_id, item.quantity],
        )?;
    }
    tx.execute("UPDATE carts SET version=version+1 WHERE id=?1", [&id])?;
    tx.commit()?;
    Ok(Json(cart))
}

fn saved_order(db: &Connection, key: &str, cart_id: &str) -> ApiResult<Option<Order>> {
    let value: Option<(String, String)> = db
        .query_row(
            "SELECT cart_id,body FROM orders WHERE idempotency_key=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match value {
        Some((id, _)) if id != cart_id => {
            Err(conflict("Idempotency key belongs to a different cart"))
        }
        Some((_, body)) => Ok(Some(decode_order(&body)?)),
        None => Ok(None),
    }
}

fn decode_order(body: &str) -> ApiResult<Order> {
    serde_json::from_str(body).map_err(|error| {
        eprintln!("order-deserialization-error: {error}");
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Stored order is invalid".into(),
        )
    })
}

async fn order_history(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<Order>>> {
    validate_id(&id)?;
    let db = state.connection()?;
    let mut statement =
        db.prepare("SELECT body FROM orders WHERE cart_id=?1 ORDER BY rowid DESC LIMIT 20")?;
    let bodies = statement.query_map([id], |row| row.get::<_, String>(0))?;
    let mut orders = Vec::new();
    for body in bodies {
        orders.push(decode_order(&body?)?);
    }
    Ok(Json(orders))
}

async fn checkout(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<Checkout>,
) -> ApiResult<Json<Order>> {
    validate_id(&id)?;
    validate_id(&request.idempotency_key)?;
    {
        let db = state.connection()?;
        if let Some(order) = saved_order(&db, &request.idempotency_key, &id)? {
            return Ok(Json(order));
        }
    }
    let (version, items) = read_cart(&state, &id)?;
    if items.is_empty() {
        return Err(bad("Cannot submit an empty cart"));
    }
    if version != request.version {
        return Err(conflict("Cart changed; reload before checkout"));
    }
    let products = catalog_products(&state).await?;
    let cart = priced_cart(&id, version, &items, &products)?;
    let order = Order {
        id: Uuid::new_v4().to_string(),
        cart_id: id.clone(),
        items: cart.items,
        total_cents: cart.total_cents,
        currency: cart.currency,
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| {
                eprintln!("clock-error: {error}");
                ApiError(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "System clock is invalid".into(),
                )
            })?
            .as_secs(),
        status: "submitted".into(),
    };
    let mut db = state.connection()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(existing) = saved_order(&tx, &request.idempotency_key, &id)? {
        return Ok(Json(existing));
    }
    let current: i64 =
        tx.query_row("SELECT version FROM carts WHERE id=?1", [&id], |r| r.get(0))?;
    if current != version {
        return Err(conflict("Cart changed during checkout; reload"));
    }
    let body = serde_json::to_string(&order).map_err(|error| {
        eprintln!("order-serialization-error: {error}");
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Order could not be serialized".into(),
        )
    })?;
    tx.execute(
        "INSERT INTO orders(id,cart_id,idempotency_key,body) VALUES(?1,?2,?3,?4)",
        params![order.id, id, request.idempotency_key, body],
    )?;
    tx.execute("DELETE FROM cart_items WHERE cart_id=?1", [&id])?;
    tx.execute("UPDATE carts SET version=version+1 WHERE id=?1", [&id])?;
    tx.commit()?;
    Ok(Json(order))
}

async fn proxy(
    state: &AppState,
    headers: &HeaderMap,
    method: reqwest::Method,
    url: String,
    body: Option<serde_json::Value>,
) -> ApiResult<Response> {
    authorize(state, headers)?;
    let mut request = state.client.request(method, url).bearer_auth(&state.token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.map_err(upstream)?;
    let status = response.status();
    let body = response
        .json::<serde_json::Value>()
        .await
        .map_err(upstream)?;
    Ok((status, Json(body)).into_response())
}

async fn backoffice_product(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(product): Json<Product>,
) -> ApiResult<Response> {
    product.validate()?;
    if id != product.id || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(bad("Invalid product ID"));
    }
    let body = serde_json::to_value(product).map_err(|e| bad(&e.to_string()))?;
    proxy(
        &state,
        &headers,
        reqwest::Method::PUT,
        format!("{}/internal/products/{id}", state.catalog),
        Some(body),
    )
    .await
}

async fn backoffice_cart(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    validate_id(&id)?;
    proxy(
        &state,
        &headers,
        reqwest::Method::GET,
        format!("{}/api/orders/carts/{id}", state.orders),
        None,
    )
    .await
}

async fn backoffice_update_cart(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(update): Json<CartUpdate>,
) -> ApiResult<Response> {
    validate_id(&id)?;
    let body = serde_json::to_value(update).map_err(|e| bad(&e.to_string()))?;
    proxy(
        &state,
        &headers,
        reqwest::Method::PUT,
        format!("{}/api/orders/carts/{id}/items", state.orders),
        Some(body),
    )
    .await
}

async fn health(State(state): State<AppState>) -> ApiResult<Json<serde_json::Value>> {
    state.connection()?.query_row("SELECT 1", [], |_| Ok(()))?;
    Ok(Json(serde_json::json!({"status": "ok"})))
}

fn initialize(
    role: &str,
    path: &str,
    seed: Option<&str>,
    token: String,
    catalog: String,
    orders: String,
) -> Result<AppState, Box<dyn std::error::Error>> {
    if token.len() < 32 {
        return Err("ADMIN_TOKEN must have at least 32 characters".into());
    }
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
    match role {
        "catalog" => {
            db.execute_batch("CREATE TABLE IF NOT EXISTS products(
                id TEXT PRIMARY KEY,sku TEXT NOT NULL,name TEXT NOT NULL,category TEXT NOT NULL,
                description TEXT NOT NULL,price_cents INTEGER NOT NULL CHECK(price_cents>0),currency TEXT NOT NULL);")?;
            let count: i64 = db.query_row("SELECT count(*) FROM products", [], |r| r.get(0))?;
            if count == 0 {
                let products: Vec<Product> =
                    serde_json::from_str(seed.ok_or("Catalog seed is required")?)?;
                if products.len() != 20 {
                    return Err("Catalog seed must contain exactly 20 products".into());
                }
                let tx = db.transaction()?;
                for p in products {
                    p.validate().map_err(|e| e.1)?;
                    tx.execute(
                        "INSERT INTO products VALUES(?1,?2,?3,?4,?5,?6,?7)",
                        params![
                            p.id,
                            p.sku,
                            p.name,
                            p.category,
                            p.description,
                            p.price_cents,
                            p.currency
                        ],
                    )?;
                }
                tx.commit()?;
            }
        }
        "orders" => db.execute_batch(
            "CREATE TABLE IF NOT EXISTS carts(id TEXT PRIMARY KEY,version INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS cart_items(cart_id TEXT NOT NULL REFERENCES carts(id),
                product_id TEXT NOT NULL,quantity INTEGER NOT NULL CHECK(quantity BETWEEN 1 AND 99),
                PRIMARY KEY(cart_id,product_id));
             CREATE TABLE IF NOT EXISTS orders(id TEXT PRIMARY KEY,cart_id TEXT NOT NULL,
                idempotency_key TEXT NOT NULL UNIQUE,body TEXT NOT NULL);",
        )?,
        "backoffice" => (),
        _ => return Err("DOMAIN must be catalog, orders or backoffice".into()),
    }
    Ok(AppState {
        db: Arc::new(Mutex::new(db)),
        token,
        catalog,
        orders,
        client: reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()?,
    })
}

fn router(role: &str, state: AppState) -> Router {
    let routes = match role {
        "catalog" => Router::new()
            .route("/api/catalog/products", get(products))
            .route("/internal/products/{id}", put(edit_product)),
        "orders" => Router::new()
            .route("/api/orders/carts/{id}", get(get_cart))
            .route("/api/orders/carts/{id}/orders", get(order_history))
            .route("/api/orders/carts/{id}/items", put(update_cart))
            .route("/api/orders/carts/{id}/checkout", post(checkout)),
        "backoffice" => Router::new()
            .route("/api/backoffice/products/{id}", put(backoffice_product))
            .route("/api/backoffice/carts/{id}", get(backoffice_cart))
            .route(
                "/api/backoffice/carts/{id}/items",
                put(backoffice_update_cart),
            ),
        _ => unreachable!("Role was validated during initialization"),
    };
    routes.route("/healthz", get(health)).with_state(state)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let role = std::env::var("DOMAIN")?;
    let seed = if role == "catalog" {
        Some(std::fs::read_to_string(std::env::var("SEED_PATH")?)?)
    } else {
        None
    };
    let path = if role == "backoffice" {
        ":memory:".into()
    } else {
        std::env::var("DATABASE_PATH")?
    };
    let state = initialize(
        &role,
        &path,
        seed.as_deref(),
        std::env::var("ADMIN_TOKEN")?,
        std::env::var("CATALOG_URL")?,
        std::env::var("ORDERS_URL")?,
    )?;
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await?;
    println!(
        "{}",
        serde_json::json!({"event": "listening", "domain": role, "port": 8080})
    );
    axum::serve(listener, router(&role, state))
        .with_graceful_shutdown(async {
            #[cfg(unix)]
            {
                match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                    Ok(mut signal) => {
                        signal.recv().await;
                    }
                    Err(error) => {
                        eprintln!("signal-handler-error: {error}");
                    }
                }
            }
            #[cfg(not(unix))]
            if let Err(error) = tokio::signal::ctrl_c().await {
                eprintln!("signal-handler-error: {error}");
            }
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
