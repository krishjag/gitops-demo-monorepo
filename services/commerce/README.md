# Commerce on AKS Automatic

Three bounded contexts, each with a React interface, Rust/Axum API and dedicated
Istio-enabled namespace. This is a private **demonstration**, not a clinical,
payment-processing or production order system.

| Context | Namespace | Responsibilities | Storage |
|---|---|---|---|
| Product catalog and search | `commerce-catalog` | Browse/search 20 products; authenticated product edits | SQLite on 1Gi managed-csi Azure Disk |
| Cart and order management | `commerce-orders` | Cart quantities, optimistic concurrency, checkout, immutable order snapshots/history | Separate SQLite database on 1Gi Azure Disk |
| Back office | `commerce-backoffice` | Authenticated orchestration of product edits and cart updates | Stateless; cannot directly mount another domain's database |

`gitops/applicationsets/commerce.yaml` adds three Applications to the existing
`root-monorepo` hierarchy on branch `aks-automatic`. The scoped `commerce`
AppProject allows only these namespaces and the required Kubernetes/Istio kinds.
All three Applications auto-sync/self-heal. Existing demo, ACA and Dapr apps are
not adopted or moved.

## Product provenance: important limitation

The Search service `pharmaos-semantic-dev-44d1b729` was found in the **Riatix**
subscription, resource group `pharmaos-semantic-lab`. On 2026-12-12 its source-IP
allowlist denied this client. Its security settings were **not changed**.
No documents were extracted and no source service keys were stored in Git.

The 20 products in [data/products.json](data/products.json) are explicitly
**synthetic medical-supply samples**, with illustrative USD prices. They are
not represented as Search exports, verified product specifications, availability,
clinical guidance or approved purchasing data. No patient information is used.
The UI labels both products and orders as demonstrations.

To replace the samples, obtain an authorized export from a permitted client:
normalize exactly 20 unique records to the JSON schema in the sample file,
validate provenance/permission, and keep the result outside public Git.
Create a `commerce-catalog-seed` Secret in `commerce-catalog` with key
`products.json`, and set Helm `seedSecretName: commerce-catalog-seed`. The API
validates required fields, positive integer-cent USD prices and the count.
Seeding happens **only when the catalog database is empty**; it never silently
overwrites edited products. Migrating an existing catalog requires an explicit,
backed-up import procedure; do not delete the PVC to reload data.

## Mesh and access

- Namespaces use managed Istio revision `asm-1-31`, not the disabling label used
  for earlier baseline experiments.
- API/UI pods receive Istio sidecars. Namespace PeerAuthentication is `STRICT`.
  DestinationRules select `ISTIO_MUTUAL` only for commerce namespace services.
- AuthorizationPolicies constrain API/UI callers to their expected SPIFFE
  service-account principals. Only the back-office API may call the catalog's
  internal product-edit route, which also checks the admin bearer token.
- A dedicated, injected Istio gateway in `commerce-catalog` routes catalog,
  order and back-office API paths and their UI paths to the correct namespaces.
  Its Service is **ClusterIP**, not a public load balancer. The private local
  ingress is HTTP; service-to-service traffic uses mesh mTLS.
- The explicitly pinned gateway proxy image matches the managed injector at
  bootstrap: `mcr.microsoft.com/oss/v2/istio/proxyv2:v1.31.4-1`. Review it when
  changing the managed mesh revision.

With the existing private Kubernetes API tunnel available, keep this foreground
port-forward running in another PowerShell terminal:

```powershell
kubectl --context aks-riatix-innov -n commerce-catalog port-forward service/commerce-gateway 8084:80 --address 127.0.0.1
```

Open:

- Catalog/search: <http://localhost:8084/>
- Cart/order history: <http://localhost:8084/cart>
- Back office: <http://localhost:8084/backoffice>

The storefront creates a random UUID cart reference in browser localStorage.
Back office can load that reference, adjust/remove quantities, and save with
optimistic version checking. A stale cart update returns HTTP 409 instead of
overwriting newer changes. Prices are read from the catalog at checkout;
submitted orders keep an immutable snapshot. The cart is cleared in the same
SQLite transaction as order creation. Retrying an idempotency key returns the
same order; the browser retains the key until success.

## Back-office credential

[Bootstrap.ps1](Bootstrap.ps1) creates a cryptographically random shared admin
token in a `commerce-admin` Secret in each domain namespace. It preserves and
checks existing credentials on rerun, and does not print the token. The apps
fail to start if a valid credential is missing. Secrets are not managed by the
public repository or embedded in images.

An authorized Kubernetes administrator can retrieve the token locally:

```powershell
$encoded = kubectl --context aks-riatix-innov -n commerce-backoffice get secret commerce-admin -o jsonpath='{.data.token}'
[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($encoded))
```

Paste it into the Back office token field. It remains in React memory only;
navigation/refresh clears it. Do not copy it to Git, shared logs or issues.
Rotation requires replacing the token in all three Secrets and restarting the
three APIs. This demo bearer token is not Entra sign-in or a multi-user audit
system. Cart UUIDs are capability-style demo references, not customer identity.
Production requires authenticated users, resource ownership checks, fine-grained
admin roles, audit trails, TLS ingress and managed secret rotation.

## Build, deploy and test

PowerShell 7, Azure CLI, kubectl, Helm 4 and Podman/Docker are required for these
scripts. Use the already-authorized Riatix Innovation Azure session.

```powershell
cd services\commerce
.\Bootstrap.ps1
.\Publish.ps1 -Tag commerce-<new-unique-version>
```

`Publish.ps1` builds Linux/amd64 multi-stage images and publishes with temporary
Entra registry credentials. It verifies tag write/delete locks and logs out.
It uses existing OS TLS trust, without disabling certificate validation.
Update `helm/values.yaml` `imageTag`, lint/render each domain variant, commit
and push `aks-automatic`. The root discovers the committed ApplicationSet.
Do not manually apply rendered workloads to bypass GitOps.

```powershell
helm lint .\helm --strict --set domain=catalog
helm lint .\helm --strict --set domain=orders
helm lint .\helm --strict --set domain=backoffice
kubectl --context aks-riatix-innov -n argocd get applications
.\Test.ps1
```

The test intentionally writes isolated sample carts/orders, checks editing,
unauthenticated rejection, search, price totals, version conflicts, idempotency
and history, and restores its temporary product edit. Test orders remain as
demo records. `.\Test.ps1 -TestPersistence` additionally replaces the single
catalog and orders API pods, checking that an edit, active cart and order history
survive. This briefly interrupts those APIs; run only in the demo environment.

Rust tests: `cargo test --locked` from `api`. On a Windows host where Cargo's
Schannel revocation check fails, use the standard Linux Rust builder rather than
disabling TLS verification. React checks: `npm ci`, `npm run build` and
`npm run lint` from `web`. Rust integration tests run all three real routers on
ephemeral local ports and temporary SQLite databases.

## Runtime/container choices

Rust 1.100 builds the dependency-locked API; distroless Debian 12 cc runs it as
non-root. It has no shell, so Kubernetes HTTP probes replace image health checks.
Node 22 builds React/TypeScript; nginx 1.28 Alpine serves the static UI as UID
10001 with a read-only root filesystem and bounded writable `/tmp`.
Both Dockerfiles have multi-stage builds, exec entrypoints and attribution
labels; runtime secrets are injected only by Kubernetes. Helm is hand-authored
to retain the monorepo's Argo conventions.

Each app and sidecar requests 100m CPU/128Mi. Six app pods plus the one-container
gateway request 1.3 CPU/1.625Gi before any AKS admission changes. API/proxy limits
are 500m/256Mi; UI limits are 200m/256Mi. All requests are explicit to avoid the
large automatic defaults. This is a single-replica, warm demo; no autoscaling.

Catalog/orders use Recreate rollouts and independent RWO PVCs, not an embedded
database shared across services. Disk persistence is not high availability,
backup or disaster recovery. PVCs opt out of Argo prune/deletion, but deleting
their **namespace** can still destroy data. New Azure Disks incur charges;
their provisioned minimum billing size may exceed the 1Gi claim.
There is no payment, tax, shipping, inventory reservation, fulfillment,
patient data, clinical decision logic or production hardening in this sample.
