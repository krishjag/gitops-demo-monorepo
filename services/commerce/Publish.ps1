[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,100}$')]
    [string]$Tag,
    [string]$SubscriptionId = '232e6dbd-8a0a-473f-9187-c86851570aa7',
    [string]$Registry = 'acrriatixinnovgitops.azurecr.io'
)
$ErrorActionPreference = 'Stop'
if ($Tag -eq 'latest') { throw 'Use a unique version tag, not latest.' }

& podman build --format docker --platform linux/amd64 -f (Join-Path $PSScriptRoot 'api\Dockerfile') -t "$Registry/commerce-api:$Tag" $PSScriptRoot
if ($LASTEXITCODE -ne 0) { throw 'Rust API image build failed.' }
& podman build --format docker --platform linux/amd64 -t "$Registry/commerce-web:$Tag" (Join-Path $PSScriptRoot 'web')
if ($LASTEXITCODE -ne 0) { throw 'React UI image build failed.' }

$aadJson = & az account get-access-token --subscription $SubscriptionId --resource https://containerregistry.azure.net -o json --only-show-errors
if ($LASTEXITCODE -ne 0) { throw 'Entra registry token acquisition failed.' }
$aad = $aadJson | ConvertFrom-Json
# Use the operating system's existing TLS trust; do not disable certificate checks.
$login = Invoke-RestMethod -Method Post -Uri "https://$Registry/oauth2/exchange" -Body @{
    grant_type = 'access_token'; service = $Registry; tenant = $aad.tenant; access_token = $aad.accessToken
}
try {
    $login.refresh_token | & podman login $Registry --username 00000000-0000-0000-0000-000000000000 --password-stdin
    if ($LASTEXITCODE -ne 0) { throw 'Temporary registry login failed.' }
    foreach ($image in @('commerce-api', 'commerce-web')) {
        & podman push "$Registry/${image}:$Tag"
        if ($LASTEXITCODE -ne 0) { throw "Image push failed: $image" }
        $access = Invoke-RestMethod -Method Post -Uri "https://$Registry/oauth2/token" -Body @{
            grant_type = 'refresh_token'; service = $Registry
            scope = "repository:${image}:pull,push,metadata_read,metadata_write"
            refresh_token = $login.refresh_token
        }
        $headers = @{ Authorization = 'Bearer ' + $access.access_token }
        Invoke-RestMethod -Method Patch -Uri "https://$Registry/acr/v1/$image/_tags/$Tag" -Headers $headers -ContentType 'application/json' -Body '{"writeEnabled":false,"deleteEnabled":false}' | Out-Null
        $metadata = Invoke-RestMethod -Uri "https://$Registry/acr/v1/$image/_tags/$Tag" -Headers $headers
        if ($metadata.tag.changeableAttributes.writeEnabled -or $metadata.tag.changeableAttributes.deleteEnabled) {
            throw "Image tag is not locked: $image"
        }
        [pscustomobject]@{ Image = "$Registry/${image}:$Tag"; Digest = $metadata.tag.digest; Locked = $true }
    }
} finally {
    & podman logout $Registry
    $aadJson = $null; $aad = $null; $login = $null; $access = $null; $headers = $null
}
