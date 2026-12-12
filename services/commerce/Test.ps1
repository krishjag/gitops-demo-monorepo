[CmdletBinding()]
param(
    [string]$BaseUrl = 'http://localhost:8084',
    [string]$KubeContext = 'aks-riatix-innov',
    [switch]$TestPersistence
)
$ErrorActionPreference = 'Stop'
$secret = & kubectl --context $KubeContext -n commerce-backoffice get secret commerce-admin -o json
if ($LASTEXITCODE -ne 0) { throw 'Unable to read the test administrator credential.' }
$token = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String(($secret | ConvertFrom-Json).data.token))
$headers = @{ Authorization = "Bearer $token" }
$base = $BaseUrl.TrimEnd('/')

function Request([string]$Path, [string]$Method = 'GET', $Body = $null, [switch]$Admin) {
    $parameters = @{ Uri = "$base$Path"; Method = $Method; TimeoutSec = 30 }
    if ($Admin) { $parameters.Headers = $headers }
    if ($null -ne $Body) { $parameters.Body = $Body | ConvertTo-Json -Depth 10; $parameters.ContentType = 'application/json' }
    $result = Invoke-RestMethod @parameters
    return $result
}

$original = $null
$edited = $false
try {
    $products = @(Request '/api/catalog/products')
    if ($products.Count -ne 20) { throw "Expected exactly 20 products; found $($products.Count)." }
    if (@(Request '/api/catalog/products?q=gauze').Count -lt 1) { throw 'Catalog search did not return gauze.' }
    $original = $products[0]
    $change = $original | ConvertTo-Json | ConvertFrom-Json
    $change.price_cents += 1
    $denied = Invoke-WebRequest "$base/api/backoffice/products/$($change.id)" -Method Put -ContentType 'application/json' -Body ($change | ConvertTo-Json) -SkipHttpErrorCheck -TimeoutSec 30
    if ($denied.StatusCode -ne 401) { throw 'Unauthenticated back-office editing was not rejected.' }
    $null = Request "/api/backoffice/products/$($change.id)" 'PUT' $change -Admin
    $edited = $true
    $updated = @(Request '/api/catalog/products') | Where-Object id -eq $change.id
    if ($updated.price_cents -ne $change.price_cents) { throw 'Back-office product edit was not saved.' }

    $cartId = [guid]::NewGuid().ToString()
    $cartPath = "/api/orders/carts/$cartId"
    $cart = Request "$cartPath/items" 'PUT' @{ version = 0; items = @(@{ product_id = $change.id; quantity = 2 }) }
    $stale = Invoke-WebRequest "$base$cartPath/items" -Method Put -ContentType 'application/json' -Body (@{ version = 0; items = @() } | ConvertTo-Json) -SkipHttpErrorCheck -TimeoutSec 30
    if ($stale.StatusCode -ne 409) { throw 'A stale cart write was not rejected.' }
    $cart = Request "/api/backoffice/carts/$cartId/items" 'PUT' @{ version = $cart.version; items = @(@{ product_id = $change.id; quantity = 3 }) } -Admin
    if ($cart.items[0].quantity -ne 3) { throw 'Back-office cart update failed.' }
    $checkout = @{ version = $cart.version; idempotency_key = [guid]::NewGuid().ToString() }
    $order = Request "$cartPath/checkout" 'POST' $checkout
    if ($order.status -ne 'submitted' -or $order.total_cents -ne $change.price_cents * 3) { throw 'Order price calculation failed.' }
    $replay = Request "$cartPath/checkout" 'POST' $checkout
    if ($replay.id -ne $order.id) { throw 'Checkout replay created a duplicate order.' }
    if (@((Request $cartPath).items).Count -ne 0) { throw 'Checkout did not clear the cart.' }
    if (@(Request "$cartPath/orders").Count -ne 1) { throw 'Order history is missing or contains a duplicate.' }

    $activeId = [guid]::NewGuid().ToString()
    $active = Request "/api/orders/carts/$activeId/items" 'PUT' @{ version = 0; items = @(@{ product_id = $change.id; quantity = 2 }) }
    if ($TestPersistence) {
        foreach ($domain in @('catalog', 'orders')) {
            $podsJson = & kubectl --context $KubeContext -n "commerce-$domain" get pods -l "app=$domain-api" -o json
            if ($LASTEXITCODE -ne 0) { throw "Unable to inspect $domain pod for persistence test." }
            $pods = @(($podsJson | ConvertFrom-Json).items | Where-Object { -not $_.metadata.deletionTimestamp })
            if ($pods.Count -ne 1) { throw "Expected one $domain pod before restart." }
            & kubectl --context $KubeContext -n "commerce-$domain" delete pod $pods[0].metadata.name --wait=true
            if ($LASTEXITCODE -ne 0) { throw "$domain test restart failed." }
            & kubectl --context $KubeContext -n "commerce-$domain" rollout status "deployment/$domain-api" --timeout=300s
            if ($LASTEXITCODE -ne 0) { throw "$domain did not recover after restart." }
        }
        $persisted = @(Request '/api/catalog/products') | Where-Object id -eq $change.id
        $persistedCart = Request "/api/orders/carts/$activeId"
        $persistedOrders = @(Request "$cartPath/orders")
        if ($persisted.price_cents -ne $change.price_cents -or
            $persistedCart.version -ne $active.version -or $persistedCart.items[0].quantity -ne 2 -or
            $persistedOrders.Count -ne 1 -or $persistedOrders[0].id -ne $order.id) {
            throw 'Catalog/cart/order data did not survive API pod replacement.'
        }
    }
    [pscustomobject]@{
        Products = $products.Count; Search = 'Passed'; ProductEditing = 'Passed'
        CartEditing = 'Passed'; VersionConflict = 'Passed'; Checkout = 'Passed'
        Idempotency = 'Passed'; OrderHistory = 'Passed'; PersistenceRestarted = [bool]$TestPersistence
        DemoOrderId = $order.id
    }
} finally {
    if ($edited) { $null = Request "/api/backoffice/products/$($original.id)" 'PUT' $original -Admin }
    $token = $null; $secret = $null; $headers = $null
}
