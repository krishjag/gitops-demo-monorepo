[CmdletBinding()]
param([string]$KubeContext = 'aks-riatix-innov')

$ErrorActionPreference = 'Stop'
$raw = & kubectl --context $KubeContext -n argocd get applications -o json
if ($LASTEXITCODE -ne 0) { throw 'Unable to read Argo CD applications.' }
$apps = ($raw | ConvertFrom-Json).items
$expected = @('root-monorepo')
foreach ($service in @('api', 'worker', 'frontend')) {
    foreach ($environment in @('dev', 'prod')) { $expected += "$service-monorepo-$environment" }
}
foreach ($name in $expected) {
    $app = @($apps | Where-Object { $_.metadata.name -eq $name })
    if ($app.Count -ne 1 -or $app[0].status.sync.status -ne 'Synced' -or
        $app[0].status.health.status -ne 'Healthy') {
        throw "Argo application $name is missing, OutOfSync or unhealthy."
    }
    if (@($app[0].status.conditions | Where-Object { $_.type -like '*Error' }).Count -gt 0) {
        throw "Argo application $name reports an error condition."
    }
    if ($name -ne 'root-monorepo' -and
        $app[0].spec.syncPolicy.automated.enabled -ne ($name -like '*-dev')) {
        throw "Unexpected auto-sync policy for $name."
    }
}

foreach ($service in @('api', 'worker', 'frontend')) {
    foreach ($environment in @('dev', 'prod')) {
        $name = "$service-monorepo-$environment"
        $namespace = "$environment-$service-monorepo"
        $deployment = if ($service -eq 'worker') { "$name-worker" } else { $name }
        $port = if ($service -eq 'frontend') { 80 } else { 8080 }
        $raw = & kubectl --context $KubeContext -n $namespace get deployment $deployment -o json
        if ($LASTEXITCODE -ne 0) { throw "Unable to inspect $namespace deployment." }
        $live = $raw | ConvertFrom-Json
        $replicas = if ($environment -eq 'prod') { 3 } else { 1 }
        if ($live.spec.replicas -ne $replicas -or $live.status.readyReplicas -ne $replicas -or
            $live.status.updatedReplicas -ne $replicas -or
            $live.status.observedGeneration -ne $live.metadata.generation) {
            throw "$namespace has not rolled out all $replicas expected replicas."
        }
        $response = & kubectl --context $KubeContext -n $namespace exec "deployment/$deployment" -- wget -qO- "http://${deployment}:$port/"
        if ($LASTEXITCODE -ne 0) { throw "$namespace Service HTTP request failed." }
        if ($service -eq 'frontend') {
            if (($response -join "`n") -notmatch 'GitOps Demo Frontend \(Monorepo\)') {
                throw "Unexpected frontend content in $namespace."
            }
        } else {
            $body = $response | ConvertFrom-Json
            if ($body.service -ne "$service-monorepo" -or $body.status -ne 'ok') {
                throw "Unexpected $service response in $namespace."
            }
        }
        [pscustomobject]@{ Application = $name; Replicas = $replicas; ServiceHTTP = 'OK' }
    }
}
