# gitops-demo-monorepo

Mono-repo variant of the GitOps demo. All three services (api, worker, frontend) and their GitOps orchestration live in a single repository.

## AKS Automatic deployment

The [commerce domain](services/commerce/README.md) adds catalog/search,
cart/orders and back-office bounded contexts with React interfaces, Rust APIs,
separate persistent databases and three Istio-enabled namespaces. Its
`commerce` ApplicationSet extends the root without changing the six original
demo Applications. The source Search service denied this client by network
policy; commerce currently uses 20 clearly labelled synthetic medical products,
not an extracted dataset.

The `aks-automatic` branch is the live GitOps branch for `aks-riatix-innov`.
`main` is unchanged. The hierarchy is:

```text
root-monorepo [monorepo-bootstrap project]
  api-monorepo ApplicationSet
    api-monorepo-dev     -> dev-api-monorepo    (1 replica, auto-sync)
    api-monorepo-prod    -> prod-api-monorepo   (3 replicas, manual sync)
  worker-monorepo ApplicationSet
    worker-monorepo-dev  -> dev-worker-monorepo (1 replica, auto-sync)
    worker-monorepo-prod -> prod-worker-monorepo (3 replicas, manual sync)
  frontend-monorepo ApplicationSet
    frontend-monorepo-dev  -> dev-frontend-monorepo (1 replica, auto-sync)
    frontend-monorepo-prod -> prod-frontend-monorepo (3 replicas, manual sync)
  commerce ApplicationSet
    commerce-catalog    -> commerce-catalog    (React + Rust, Istio)
    commerce-orders     -> commerce-orders     (React + Rust, Istio)
    commerce-backoffice -> commerce-backoffice (React + Rust, Istio)
```

These are demo environments, not a production-certified platform.
The existing Argo CD installation is reused; this does not install another one.
The restrictive default project remains unchanged.

## Directory structure

```
gitops-demo-monorepo/
  services/
    api/helm/          # API service Helm chart (port 8080)
    worker/helm/       # Worker service Helm chart (port 8080)
    frontend/helm/     # Frontend Service port 80, container port 8080
  gitops/
    bootstrap/         # Two scoped AppProjects and root Application
    applicationsets/   # Per-service ApplicationSets (dev + prod)
    Test.ps1           # Read-only live reconciliation/Service HTTP checks
  .github/workflows/  # CI/CD pipelines
```

## Bootstrap

Protect writes to the live branch: app-of-apps configuration is administrative
code. The bootstrap project can manage ApplicationSets only in `argocd`; the
workload project permits Deployments/Services in exactly the six demo namespaces
and Namespace creation. It cannot deploy into `argocd`, Dapr or system namespaces.
Bootstrap projects are applied explicitly, outside the root's reconciled path,
so the root cannot change its own project permissions.

From a checkout of `aks-automatic`, with the private API tunnel connected:

```powershell
kubectl --context aks-riatix-innov apply --dry-run=server -f .\gitops\bootstrap
kubectl --context aks-riatix-innov apply -f .\gitops\bootstrap\projects.yaml
kubectl --context aks-riatix-innov apply -f .\gitops\bootstrap\root.yaml
kubectl --context aks-riatix-innov -n argocd get applications,applicationsets
```

Only the root and projects are applied manually. Argo fetches the committed
ApplicationSets and charts directly from GitHub. Dev synchronizes automatically.
In Argo CD, select each `*-prod` app and **Sync** for the initial rollout and for
later approved changes; prod automatic sync is explicitly disabled in Git.
Keep `CreateNamespace=true` selected for an initial sync. A Kubernetes
`operation.sync` request must include the sync options explicitly; omitting
them from a manual request will not create the destination namespace.

## Reconciliation and access

- Root: auto-sync/self-heal, with automatic pruning disabled to prevent removal
  of an ApplicationSet merely because its file was removed.
- Dev: auto-sync, self-heal and pruning for chart-managed resources.
- Prod: manual sync. ApplicationSets enforce this policy; do not try to enable
  prod auto-sync by patching a generated Application.
- ApplicationSet deletion preserves workload resources. Deleting Applications
  alone is not a workload cleanup procedure. Namespace deletion is destructive
  and must be separately reviewed.
- Both environments explicitly disable Istio injection for this baseline and
  do not enable Dapr. The separate Dapr experiment is unchanged.

All Services are private ClusterIP; no public ingress or load balancer is added.
Argo CD remains at <https://localhost:8081> through the existing tunnel and Entra
SSO. Its previously documented workstation certificate-trust limitation remains.

```powershell
.\gitops\Test.ps1
kubectl --context aks-riatix-innov -n dev-frontend-monorepo port-forward service/frontend-monorepo-dev 8083:80 --address 127.0.0.1
```

Keep the foreground port-forward open and visit <http://localhost:8083>.
The verification script checks all seven Applications, sync policies, desired
replica counts and all six Service HTTP responses. Dev self-healing can be
tested by temporarily scaling its API Deployment to two replicas; Argo should
restore the Git-defined one replica. Do not perform that test on prod.

## Images, resource bounds and costs

Images are built from the three actual service directories, not substituted
hello-world images. ACR Basic registry `acrriatixinnovgitops.azurecr.io` uses
Entra authentication with admin/anonymous access disabled. The AKS kubelet
identity has registry-scoped AcrPull; no image-pull secret is stored in Git.
Initial tag `aks-20261212-1` is locked against writes/deletion for all three
images. Use a new unique tag for each build, then update the environment values
files and commit/push the live branch.

API and worker retain the repository's Node 20 Alpine base family. Frontend uses
nginx 1.28 Alpine on unprivileged port 8080. All images run as UID 10001, include
health checks, and have Kubernetes readiness/liveness probes. Review/upgrade
runtime support before any production use.

Each original demo pod requests 100m CPU/128Mi and is limited to 250m/256Mi.
Those 12 steady-state pods request 1.2 CPU/1.5Gi total; rolling updates require
temporary headroom. There are no additional service-mesh sidecars in these
namespaces. ACR Basic adds an ongoing registry/storage charge; existing AKS,
firewall, access and monitoring charges continue. Commerce has additional,
separately documented app/sidecar/gateway requests and persistent disks.

AKS egress must allow `github.com`, the registry login hostname and its actual
blob storage endpoint. At bootstrap the observed layer redirect was
`eus2managed90.blob.core.windows.net`; an Azure-managed storage endpoint can
change. Diagnose an image-pull failure before updating the narrow allowlist;
do not disable TLS verification or allow all internet destinations.

## Updating and validation

Build each service with `podman build --format docker --platform linux/amd64`
(or Docker), authenticate to ACR using Entra, push a **new** unique tag and lock
it. Update `values-dev.yaml` on `aks-automatic`; Argo polls Git and deploys dev.
After validation, update `values-prod.yaml`, review that Git change, and manually
sync each approved prod app. Changes to shared chart templates also await manual
prod sync; they are not isolated by the environment image values.

Run `helm lint` and `helm template` for each service with both environment values,
and server-dry-run the bootstrap/ApplicationSet manifests before publishing.
After reconciliation, run [gitops/Test.ps1](gitops/Test.ps1).

The original `.github/workflows` are retained as examples, **not configured for
this branch/registry**: they target `main` and the old registry/secrets. They
were not run for this deployment. Do not use their runtime prod-sync patching
as an approval gate: ApplicationSets reconcile generated Application policies.
CI automation/OIDC and protected-branch enforcement are separate setup steps;
no long-lived ACR or Argo CD credentials were added to GitHub.

## Dockerfile validation

The following baseline applies to each of
[api/Dockerfile](services/api/Dockerfile),
[worker/Dockerfile](services/worker/Dockerfile), and
[frontend/Dockerfile](services/frontend/Dockerfile). Line numbers below refer to
the original files.

### Score
- **Grade:** C (60/100) before remediation; A (100/100) after.
- **Priority:** high before remediation; low after.
- **Strategy:** rewrite final-stage runtime setup.

### Issues (4 per Dockerfile)

#### Security (1)
- *error* `no-root-user` (line 1) - No explicit non-root runtime user.

#### Performance (1)
- *info* `dependency-order` (line 3) - Broad source copy before package manifest.

#### Best practices (2)
- *info* `require-healthcheck` (line 1) - No image health check.
- *info* `missing-attribution-labels` (line 1) - No containerization attribution.

### Result
Wrote remediated Dockerfiles; four baseline issues fixed in each.

### Diff summary
- **Added:** explicit manifest/source copies, non-root user, health check, label.
- **Removed:** broad `COPY . .`.
- **Modified:** frontend nginx version tag/configuration and unprivileged port.

### Next steps
1. Rebuild completed with Linux/amd64 Docker-format images.
2. Baseline self-check passed with no remaining listed-rule findings.
3. Use the existing Helm readiness/liveness probes; image HTTP smoke tests passed.

## Multi-Repo Variant

For the multi-repo layout where each service and GitOps config live in separate repositories, see:

- [gitops-demo-gitops](https://github.com/krishjag/gitops-demo-gitops) -- GitOps orchestration repo
- [gitops-demo-api](https://github.com/krishjag/gitops-demo-api) -- API service
- [gitops-demo-worker](https://github.com/krishjag/gitops-demo-worker) -- Worker service
- [gitops-demo-frontend](https://github.com/krishjag/gitops-demo-frontend) -- Frontend service
