use super::*;
use tempfile::TempDir;
use tokio::task::JoinHandle;

const TOKEN: &str = "test-only-administrator-token-123456789";
const SEED: &str = include_str!("../../data/products.json");

struct Demo {
    _directory: TempDir,
    catalog: AppState,
    catalog_url: String,
    orders_url: String,
    backoffice_url: String,
    handles: Vec<JoinHandle<()>>,
}

impl Drop for Demo {
    fn drop(&mut self) {
        for handle in &self.handles {
            handle.abort();
        }
    }
}

async fn serve(role: &str, state: AppState) -> (String, JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let app = router(role, state);
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (address, handle)
}

async fn demo() -> Demo {
    let directory = tempfile::tempdir().unwrap();
    let catalog = initialize(
        "catalog",
        directory.path().join("catalog.db").to_str().unwrap(),
        Some(SEED),
        TOKEN.into(),
        "".into(),
        "".into(),
    )
    .unwrap();
    let (catalog_url, a) = serve("catalog", catalog.clone()).await;
    let orders = initialize(
        "orders",
        directory.path().join("orders.db").to_str().unwrap(),
        None,
        TOKEN.into(),
        catalog_url.clone(),
        "".into(),
    )
    .unwrap();
    let (orders_url, b) = serve("orders", orders).await;
    let backoffice = initialize(
        "backoffice",
        ":memory:",
        None,
        TOKEN.into(),
        catalog_url.clone(),
        orders_url.clone(),
    )
    .unwrap();
    let (backoffice_url, c) = serve("backoffice", backoffice).await;
    Demo {
        _directory: directory,
        catalog,
        catalog_url,
        orders_url,
        backoffice_url,
        handles: vec![a, b, c],
    }
}

#[tokio::test]
async fn catalog_has_twenty_searchable_products_and_authenticated_persistent_edits() {
    let demo = demo().await;
    let client = reqwest::Client::new();
    let all: Vec<Product> = client
        .get(format!("{}/api/catalog/products", demo.catalog_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(all.len(), 20);
    let matches: Vec<Product> = client
        .get(format!("{}/api/catalog/products?q=gauze", demo.catalog_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(matches.len(), 1);
    let mut product = matches[0].clone();
    product.price_cents = 1234;
    let url = format!(
        "{}/api/backoffice/products/{}",
        demo.backoffice_url, product.id
    );
    assert_eq!(
        client
            .put(&url)
            .json(&product)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .put(&url)
            .bearer_auth(TOKEN)
            .json(&product)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let reloaded = initialize(
        "catalog",
        demo._directory.path().join("catalog.db").to_str().unwrap(),
        Some(SEED),
        TOKEN.into(),
        "".into(),
        "".into(),
    )
    .unwrap();
    assert_eq!(
        products_from_db(&reloaded, "gauze").unwrap()[0].price_cents,
        1234
    );
    product.price_cents = -1;
    assert_eq!(
        client
            .put(&url)
            .bearer_auth(TOKEN)
            .json(&product)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn cart_versions_quantities_and_backoffice_updates_are_enforced() {
    let demo = demo().await;
    let client = reqwest::Client::new();
    let id = Uuid::new_v4();
    let url = format!("{}/api/orders/carts/{id}/items", demo.orders_url);
    let mut update = CartUpdate {
        version: 0,
        items: vec![Item {
            product_id: "med-001".into(),
            quantity: 2,
        }],
    };
    assert_eq!(
        client
            .put(&url)
            .json(&update)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .put(&url)
            .json(&update)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    update.version = 1;
    update.items[0].quantity = 100;
    assert_eq!(
        client
            .put(&url)
            .json(&update)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    update.items[0].quantity = 3;
    let admin_url = format!("{}/api/backoffice/carts/{id}/items", demo.backoffice_url);
    assert_eq!(
        client
            .put(&admin_url)
            .json(&update)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let result: Cart = client
        .put(&admin_url)
        .bearer_auth(TOKEN)
        .json(&update)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result.version, 2);
    assert_eq!(result.items[0].quantity, 3);
    update.version = i64::MAX;
    assert_eq!(
        client
            .put(&url)
            .json(&update)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn checkout_is_atomic_idempotent_and_preserves_a_price_snapshot() {
    let demo = demo().await;
    let client = reqwest::Client::new();
    let id = Uuid::new_v4();
    let url = format!("{}/api/orders/carts/{id}", demo.orders_url);
    let update = CartUpdate {
        version: 0,
        items: vec![Item {
            product_id: "med-001".into(),
            quantity: 2,
        }],
    };
    let cart: Cart = client
        .put(format!("{url}/items"))
        .json(&update)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut request = Checkout {
        version: cart.version - 1,
        idempotency_key: Uuid::new_v4().to_string(),
    };
    assert_eq!(
        client
            .post(format!("{url}/checkout"))
            .json(&request)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    request.version = cart.version;
    let order: Order = client
        .post(format!("{url}/checkout"))
        .json(&request)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(order.total_cents, 2598);
    assert_eq!(order.status, "submitted");
    let replay: Order = client
        .post(format!("{url}/checkout"))
        .json(&request)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(order.id, replay.id);
    let history: Vec<Order> = client
        .get(format!("{url}/orders"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, order.id);
    let empty: Cart = client.get(&url).send().await.unwrap().json().await.unwrap();
    assert!(empty.items.is_empty());
    assert_eq!(empty.version, cart.version + 1);
    request.idempotency_key = Uuid::new_v4().to_string();
    request.version = empty.version;
    assert_eq!(
        client
            .post(format!("{url}/checkout"))
            .json(&request)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    demo.catalog
        .connection()
        .unwrap()
        .execute(
            "UPDATE products SET price_cents=5000 WHERE id='med-001'",
            [],
        )
        .unwrap();
    assert_eq!(order.items[0].product.price_cents, 1299);
}

#[tokio::test]
async fn invalid_products_and_catalog_outages_do_not_mutate_a_cart() {
    let demo = demo().await;
    let client = reqwest::Client::new();
    let id = Uuid::new_v4();
    let url = format!("{}/api/orders/carts/{id}", demo.orders_url);
    let update = CartUpdate {
        version: 0,
        items: vec![Item {
            product_id: "not-real".into(),
            quantity: 1,
        }],
    };
    assert_eq!(
        client
            .put(format!("{url}/items"))
            .json(&update)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let cart: Cart = client.get(&url).send().await.unwrap().json().await.unwrap();
    assert_eq!(cart.version, 0);
    assert!(cart.items.is_empty());
    demo.handles[0].abort();
    tokio::task::yield_now().await;
    assert_eq!(
        client
            .put(format!("{url}/items"))
            .json(&update)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}
