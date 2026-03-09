# gitops-demo-monorepo

Mono-repo variant of the GitOps demo. All three services (api, worker, frontend) and their GitOps orchestration live in a single repository.

## Directory Structure

```
gitops-demo-monorepo/
  services/
    api/helm/          # API service Helm chart (port 8080)
    worker/helm/       # Worker service Helm chart (port 8080)
    frontend/helm/     # Frontend service Helm chart (port 80)
  gitops/
    bootstrap/         # Root ArgoCD Application (app-of-apps)
    applicationsets/   # Per-service ApplicationSets (dev + prod)
  .github/workflows/  # CI/CD pipelines
```

## Bootstrap

Apply the root Application to kick off ArgoCD management:

```bash
kubectl apply -f gitops/bootstrap/root.yaml
```

ArgoCD will discover the ApplicationSets in `gitops/applicationsets/` and create per-environment Applications for each service.

## Environments

- **dev** -- auto-deployed on push to `main` when service source changes
- **prod** -- promoted via `workflow_dispatch` (Promote to Prod workflow), creates a PR for review

Environments are namespace-based (`dev-api`, `prod-api`, etc.) on a single AKS cluster.

## CI Workflows

| Workflow | Trigger | Description |
|---|---|---|
| Deploy to Dev | Push to `main` (service source changes) | Detects which services changed, builds and pushes images, updates `values-dev.yaml` |
| Promote to Prod | Manual dispatch | Creates a PR to update `values-prod.yaml` with a specific image tag |
| Prod Sync Gate | Push to `main` (Helm templates/Chart.yaml) | Pauses prod auto-sync for affected services and creates an issue for review |

## Multi-Repo Variant

For the multi-repo layout where each service and GitOps config live in separate repositories, see:

- [gitops-demo-gitops](https://github.com/krishjag/gitops-demo-gitops) -- GitOps orchestration repo
- [gitops-demo-api](https://github.com/krishjag/gitops-demo-api) -- API service
- [gitops-demo-worker](https://github.com/krishjag/gitops-demo-worker) -- Worker service
- [gitops-demo-frontend](https://github.com/krishjag/gitops-demo-frontend) -- Frontend service
