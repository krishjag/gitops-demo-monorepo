[CmdletBinding()]
param([string]$KubeContext = 'aks-riatix-innov')
$ErrorActionPreference = 'Stop'

$namespaces = @('commerce-catalog', 'commerce-orders', 'commerce-backoffice')
$token = $null
$missing = @()
foreach ($namespace in $namespaces) {
    $manifest = @{
        apiVersion = 'v1'; kind = 'Namespace'
        metadata = @{
            name = $namespace
            labels = @{ 'istio.io/rev' = 'asm-1-31'; 'riatix.com/domain' = 'commerce' }
        }
    } | ConvertTo-Json -Depth 6
    $manifest | & kubectl --context $KubeContext apply -f -
    if ($LASTEXITCODE -ne 0) { throw "Namespace bootstrap failed: $namespace" }
    $json = & kubectl --context $KubeContext -n $namespace get secret commerce-admin --ignore-not-found -o json
    if ($LASTEXITCODE -ne 0) { throw "Unable to inspect admin secret in $namespace." }
    if ($json) {
        $existing = ($json | ConvertFrom-Json).data.token
        if (-not $existing) { throw "Admin secret in $namespace has no token." }
        $decoded = [Text.UTF8Encoding]::new($false, $true).GetString([Convert]::FromBase64String($existing))
        if ($decoded.Length -lt 32) { throw "Admin token in $namespace is too short." }
        if ($token -and $token -cne $existing) { throw 'Existing domain admin tokens differ; reconcile them explicitly.' }
        $token = $existing
    } else { $missing += $namespace }
}
if (-not $token) {
    $raw = [Convert]::ToHexString([Security.Cryptography.RandomNumberGenerator]::GetBytes(32))
    $token = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($raw))
    $raw = $null
}
foreach ($namespace in $missing) {
    @{
        apiVersion = 'v1'; kind = 'Secret'; type = 'Opaque'
        metadata = @{ name = 'commerce-admin'; namespace = $namespace }
        data = @{ token = $token }
    } | ConvertTo-Json -Depth 5 | & kubectl --context $KubeContext create -f -
    if ($LASTEXITCODE -ne 0) { throw "Admin secret bootstrap failed: $namespace" }
}
$token = $null; $existing = $null; $decoded = $null; $json = $null
& kubectl --context $KubeContext apply -f (Join-Path $PSScriptRoot '..\..\gitops\bootstrap\commerce-project.yaml')
if ($LASTEXITCODE -ne 0) { throw 'Commerce AppProject bootstrap failed.' }
Write-Output 'Commerce namespaces, matching admin secrets and scoped project are ready. Secret values were not printed.'
