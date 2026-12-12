import { useEffect, useState } from 'react'
import type { FormEvent } from 'react'
import './App.css'

type Product = {
  id: string; sku: string; name: string; category: string; description: string
  price_cents: number; currency: string
}
type Item = { product_id: string; quantity: number }
type Cart = {
  id: string; version: number; total_cents: number; currency: string
  items: { product: Product; quantity: number; line_total_cents: number }[]
}
type Order = { id: string; total_cents: number; status: string; created_at: number }

const money = (cents: number) => new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }).format(cents / 100)
const cartKey = 'riatix-commerce-cart'
const storedCartId = localStorage.getItem(cartKey)
const cartId = storedCartId && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(storedCartId) ? storedCartId : crypto.randomUUID()
localStorage.setItem(cartKey, cartId)

async function api<T>(path: string, method = 'GET', body?: unknown, token?: string): Promise<T> {
  const response = await fetch(path, {
    method,
    headers: { 'Content-Type': 'application/json', ...(token ? { Authorization: `Bearer ${token}` } : {}) },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  })
  if (!response.ok) {
    const text = await response.text()
    throw new Error(`Request failed (${response.status}): ${text}`)
  }
  return response.json() as Promise<T>
}

function ProductForm({ product, busy, onSave }: {
  product: Product; busy: boolean; onSave: (product: Product) => void
}) {
  const [draft, setDraft] = useState(product)
  const [price, setPrice] = useState((product.price_cents / 100).toFixed(2))
  const submit = (event: FormEvent) => {
    event.preventDefault()
    const [whole, fraction = ''] = price.split('.')
    onSave({ ...draft, price_cents: Number(whole) * 100 + Number(fraction.padEnd(2, '0')) })
  }
  return <form className="panel editor" onSubmit={submit}>
    <span className="eyebrow">EDIT PRODUCT / {product.sku}</span>
    <label>Name<input required maxLength={160} value={draft.name} onChange={e => setDraft({ ...draft, name: e.target.value })} /></label>
    <label>Category<input required maxLength={80} value={draft.category} onChange={e => setDraft({ ...draft, category: e.target.value })} /></label>
    <label>Description<textarea maxLength={1000} value={draft.description} onChange={e => setDraft({ ...draft, description: e.target.value })} /></label>
    <label>Price (USD)<input required inputMode="decimal" pattern="[0-9]+(\.[0-9]{1,2})?" value={price} onChange={e => setPrice(e.target.value)} /></label>
    <button disabled={busy} type="submit">Save product</button>
  </form>
}

function App() {
  const page = location.pathname.startsWith('/backoffice') ? 'backoffice' : location.pathname.startsWith('/cart') ? 'cart' : 'catalog'
  const [products, setProducts] = useState<Product[]>([])
  const [cart, setCart] = useState<Cart | null>(null)
  const [draftItems, setDraftItems] = useState<Item[]>([])
  const [query, setQuery] = useState('')
  const [category, setCategory] = useState('All supplies')
  const [busy, setBusy] = useState(false)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')
  const [order, setOrder] = useState<Order | null>(null)
  const [history, setHistory] = useState<Order[]>([])
  const [token, setToken] = useState('')
  const [editing, setEditing] = useState<Product | null>(null)
  const [adminCartId, setAdminCartId] = useState(cartId)
  const [adminCart, setAdminCart] = useState<Cart | null>(null)

  const acceptCart = (value: Cart) => {
    setCart(value)
    setDraftItems(value.items.map(item => ({ product_id: item.product.id, quantity: item.quantity })))
  }
  useEffect(() => {
    const controller = new AbortController()
    const load = async () => {
      try {
        const [catalog, currentCart, orders] = await Promise.all([
          api<Product[]>('/api/catalog/products'), api<Cart>(`/api/orders/carts/${cartId}`),
          api<Order[]>(`/api/orders/carts/${cartId}/orders`),
        ])
        if (!controller.signal.aborted) { setProducts(catalog); acceptCart(currentCart); setHistory(orders) }
      } catch (failure) {
        if (!controller.signal.aborted) setError(failure instanceof Error ? failure.message : String(failure))
      } finally {
        if (!controller.signal.aborted) setLoading(false)
      }
    }
    void load()
    return () => controller.abort()
  }, [])

  const run = async (work: () => Promise<void>) => {
    setBusy(true); setError(''); setMessage('')
    try { await work() }
    catch (failure) { setError(failure instanceof Error ? failure.message : String(failure)) }
    finally { setBusy(false) }
  }
  const saveCart = async (items: Item[]) => {
    if (!cart) throw new Error('Load the cart before editing')
    acceptCart(await api<Cart>(`/api/orders/carts/${cartId}/items`, 'PUT', {
      version: cart.version, items: items.filter(item => item.quantity > 0),
    }))
    sessionStorage.removeItem(`checkout-${cartId}`)
  }
  const addProduct = (product: Product) => void run(async () => {
    if (!cart) throw new Error('Cart is unavailable; reload the page')
    const items = cart.items.map(item => ({ product_id: item.product.id, quantity: item.quantity }))
    const existing = items.find(item => item.product_id === product.id)
    if (existing) existing.quantity += 1
    else items.push({ product_id: product.id, quantity: 1 })
    await saveCart(items)
    setMessage(`${product.name} added to cart`)
  })
  const submitOrder = () => void run(async () => {
    if (!cart) throw new Error('Cart is unavailable')
    const key = sessionStorage.getItem(`checkout-${cartId}`) ?? crypto.randomUUID()
    sessionStorage.setItem(`checkout-${cartId}`, key)
    const placed = await api<Order>(`/api/orders/carts/${cartId}/checkout`, 'POST', { version: cart.version, idempotency_key: key })
    setOrder(placed)
    setHistory(await api<Order[]>(`/api/orders/carts/${cartId}/orders`))
    acceptCart(await api<Cart>(`/api/orders/carts/${cartId}`))
    sessionStorage.removeItem(`checkout-${cartId}`)
  })
  const visible = products.filter(product => category === 'All supplies' || product.category === category)
  const quantity = cart?.items.reduce((sum, item) => sum + item.quantity, 0) ?? 0
  const changed = JSON.stringify(draftItems) !== JSON.stringify(cart?.items.map(item => ({ product_id: item.product.id, quantity: item.quantity })) ?? [])

  return <>
    <div className="demo-strip">RIATIX INNOVATION LAB <span>Synthetic catalog. Demo orders only. No payments or patient data.</span></div>
    <header>
      <a className="brand" href="/"><span className="brand-mark">+</span><span>riatix <strong>commerce</strong><small>MEDICAL SUPPLY WORKSPACE</small></span></a>
      <nav aria-label="Main navigation">
        <a aria-current={page === 'catalog' ? 'page' : undefined} href="/">Catalog &amp; search</a>
        <a aria-current={page === 'cart' ? 'page' : undefined} href="/cart">Cart &amp; orders <b>{quantity}</b></a>
        <a aria-current={page === 'backoffice' ? 'page' : undefined} href="/backoffice">Back office</a>
      </nav>
    </header>
    <main>
      <div className="page-heading"><div><span className="eyebrow">COMMERCE / {page.toUpperCase()}</span>
        <h1>{page === 'catalog' ? 'Everyday essentials.\nOne connected catalog.' : page === 'cart' ? 'Your supply cart.' : 'Your operations workspace.'}</h1>
        <p>{page === 'catalog' ? 'Explore demonstration medical supplies, build a cart, and try the complete ordering flow.' : page === 'cart' ? 'Review quantities and submit a sample order. Prices are confirmed by the catalog at checkout.' : 'Manage products and update a cart through the dedicated back-office API.'}</p>
      </div><span className="environment"><i />AKS Automatic / Istio mesh</span></div>
      {error && <div role="alert" className="notice error">{error} <button className="link" onClick={() => location.reload()}>Reload latest data</button></div>}
      {message && <div role="status" className="notice success">{message}</div>}
      {loading && <p role="status">Loading your workspace...</p>}

      {page === 'catalog' && <>
        <form className="search-bar" onSubmit={event => {
          event.preventDefault()
          void run(async () => { setProducts(await api<Product[]>(`/api/catalog/products?q=${encodeURIComponent(query)}`)); setCategory('All supplies') })
        }}>
          <label className="search-label">Search supplies<input placeholder="Try gloves, gauze, or diagnostic equipment" maxLength={160} value={query} onChange={e => setQuery(e.target.value)} /></label>
          <button type="submit" disabled={busy}>Search catalog</button>
          <label>Category<select value={category} onChange={e => setCategory(e.target.value)}>
            <option>All supplies</option>{[...new Set(products.map(product => product.category))].sort().map(value => <option key={value}>{value}</option>)}
          </select></label>
        </form>
        <div className="section-title"><h2>Supply collection <span>{visible.length} products</span></h2><span>USD / sample pricing</span></div>
        {!loading && visible.length === 0 && <p>No products match your search.</p>}
        <div className="product-grid">{visible.map((product, index) => <article className="product-card" key={product.id}>
          <div className={`product-visual shade-${index % 4}`}><span className="supply-symbol">+</span><span>{product.category}</span><small>{product.sku}</small></div>
          <div className="product-body"><span className="eyebrow">{product.category}</span><h3>{product.name}</h3><p>{product.description}</p>
            <div className="product-bottom"><strong>{money(product.price_cents)}</strong><button disabled={busy || !cart} onClick={() => addProduct(product)}>Add to cart</button></div>
          </div>
        </article>)}</div>
      </>}

      {page === 'cart' && <>
        {order && <section className="panel confirmation" role="status"><span className="eyebrow">ORDER SUBMITTED</span><h2>Thank you. Your demo order is in.</h2><p>Order ID: <code>{order.id}</code></p><strong>{money(order.total_cents)}</strong><p>No payment was taken. This is a demonstration order.</p></section>}
        <div className="cart-layout"><section className="panel"><div className="section-title"><h2>Cart items</h2><button className="link" disabled={busy} onClick={() => void run(async () => acceptCart(await api<Cart>(`/api/orders/carts/${cartId}`)))}>Refresh cart</button></div>
          <p className="muted cart-reference">Cart reference: <code>{cartId}</code></p>
          {cart?.items.length === 0 && <p>Your cart is empty. <a href="/">Explore the catalog</a></p>}
          {cart?.items.map(item => <div className="cart-line" key={item.product.id}><div><strong>{item.product.name}</strong><small>{money(item.product.price_cents)} each</small></div>
            <label>Quantity<input aria-label={`Quantity for ${item.product.name}`} type="number" min={0} max={99} value={draftItems.find(draft => draft.product_id === item.product.id)?.quantity ?? 0} onChange={e => setDraftItems(draftItems.map(draft => draft.product_id === item.product.id ? { ...draft, quantity: Number(e.target.value) } : draft))} /></label>
            <strong>{money(item.line_total_cents)}</strong>
          </div>)}
          {Boolean(cart?.items.length) && <button className="secondary" disabled={busy || !changed} onClick={() => void run(async () => { await saveCart(draftItems); setMessage('Cart quantities saved') })}>Save quantities</button>}
        </section><aside className="panel summary"><span className="eyebrow">ORDER SUMMARY</span><h2>{money(cart?.total_cents ?? 0)}</h2><p>{quantity} items / USD</p><p className="muted">Demo subtotal only. Shipping, tax, inventory reservation and payment are not implemented.</p>
          <button disabled={busy || changed || !cart?.items.length} onClick={submitOrder}>{busy ? 'Working...' : 'Submit demo order'}</button>{changed && <small>Save your quantity changes before checkout.</small>}
        </aside></div>
        <section className="panel order-history"><h2>Order history</h2><p className="muted">The latest 20 orders for this browser's cart reference.</p>
          {history.length === 0 && <p>No orders submitted yet.</p>}
          {history.map(saved => <div className="cart-line" key={saved.id}><div><strong>{saved.status}</strong><small>Order <code>{saved.id}</code></small><small>{new Date(saved.created_at * 1000).toLocaleString()}</small></div><strong>{money(saved.total_cents)}</strong></div>)}
        </section>
      </>}

      {page === 'backoffice' && <>
        <section className="panel admin-access"><div><span className="eyebrow">RESTRICTED WORKSPACE</span><h2>Back-office access</h2><p className="muted">Enter the cluster-provisioned admin token. It stays in memory and is never saved by this page.</p></div><label>Admin token<input type="password" autoComplete="off" value={token} onChange={e => setToken(e.target.value)} placeholder="Paste your back-office token" /></label></section>
        <div className="admin-layout"><section className="panel"><h2>Product editing</h2><p className="muted">Edits are stored in the catalog domain's database.</p>
          <div className="admin-products">{products.map(product => <div key={product.id}><span><strong>{product.name}</strong><small>{product.sku} / {money(product.price_cents)}</small></span><button className="secondary" disabled={busy || token.length < 32} onClick={() => setEditing(product)}>Edit</button></div>)}</div>
        </section><div>
          {editing ? <ProductForm key={editing.id} product={editing} busy={busy || token.length < 32} onSave={product => void run(async () => {
            await api<Product>(`/api/backoffice/products/${product.id}`, 'PUT', product, token)
            setProducts(await api<Product[]>('/api/catalog/products')); setEditing(null); setMessage('Product updated in the catalog')
          })} /> : <section className="panel editor-placeholder"><span className="supply-symbol">+</span><h2>Keep your catalog current.</h2><p>Select a product to edit its name, category, description or price.</p></section>}
          <section className="panel admin-cart"><h2>Cart operations</h2><form onSubmit={e => { e.preventDefault(); void run(async () => setAdminCart(await api<Cart>(`/api/backoffice/carts/${encodeURIComponent(adminCartId)}`, 'GET', undefined, token))) }}>
            <label>Cart reference<input required value={adminCartId} onChange={e => { setAdminCartId(e.target.value); setAdminCart(null) }} /></label><button disabled={busy || token.length < 32}>Load cart</button>
          </form>{adminCart && <><p className="muted">Version {adminCart.version}. Set quantity to zero to remove a line.</p>
            {adminCart.items.length === 0 && <p>This cart is empty.</p>}
            {adminCart.items.map(item => <label className="admin-quantity" key={item.product.id}>{item.product.name}<input type="number" min={0} max={99} value={item.quantity} onChange={e => setAdminCart({ ...adminCart, items: adminCart.items.map(line => line.product.id === item.product.id ? { ...line, quantity: Number(e.target.value) } : line) })} /></label>)}
            <button disabled={busy || token.length < 32} onClick={() => void run(async () => {
              const saved = await api<Cart>(`/api/backoffice/carts/${adminCart.id}/items`, 'PUT', { version: adminCart.version, items: adminCart.items.filter(item => item.quantity > 0).map(item => ({ product_id: item.product.id, quantity: item.quantity })) }, token)
              setAdminCart(saved); if (saved.id === cartId) acceptCart(saved); setMessage('Cart updated by back office')
            })}>Save cart update</button>
          </>}
          </section>
        </div></div>
      </>}
    </main>
    <footer><span>riatix commerce / innovation environment</span><span>React + Rust / three domain namespaces / persistent SQLite</span></footer>
  </>
}

export default App
