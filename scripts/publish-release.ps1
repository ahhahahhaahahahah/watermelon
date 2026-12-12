param(
    [string]$Version = '',
    [string]$Notes = '',
    [switch]$SkipBuild
)

# Builds and publishes an application release.
#
# The installer is built from the current sources, hashed, described by a signed
# update manifest and uploaded together with that manifest. The release is the
# latest one, which is where the application looks for updates.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

if ([string]::IsNullOrEmpty($Version)) {
    $cargo = Get-Content (Join-Path $root 'Cargo.toml') -Raw
    $workspace = [regex]::Match($cargo, '(?ms)\[workspace\.package\](.*?)(\r?\n\[|\z)')
    $versionMatch = [regex]::Match($workspace.Groups[1].Value, 'version\s*=\s*"([^"]+)"')
    if (-not $versionMatch.Success) { throw 'cannot read the workspace version' }
    $Version = $versionMatch.Groups[1].Value
}

if ([string]::IsNullOrEmpty($Notes)) {
    $Notes = "Watermelon $Version"
}

if (-not $SkipBuild) {
    & (Join-Path $PSScriptRoot 'build.ps1')
    if ($LASTEXITCODE -ne 0) { throw 'build failed' }
}

$installer = Join-Path $root "dist/Watermelon-$Version-Setup.exe"
if (-not (Test-Path $installer)) { throw "installer not found: $installer" }

function Get-Sha256([string]$Path) {
    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $sha = [System.Security.Cryptography.SHA256]::Create()
        $hash = $sha.ComputeHash($stream)
        return ([System.BitConverter]::ToString($hash) -replace '-', '').ToLowerInvariant()
    } finally {
        $stream.Dispose()
    }
}

$repository = (& gh repo view --json nameWithOwner -q .nameWithOwner).Trim()
if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrEmpty($repository)) {
    throw 'cannot resolve the repository; authenticate gh first'
}

$fileName = Split-Path -Leaf $installer
$manifest = [ordered]@{
    format = 1
    version = $Version
    url = "https://github.com/$repository/releases/download/v$Version/$fileName"
    sha256 = (Get-Sha256 $installer)
    size = (Get-Item $installer).Length
    notes = $Notes
}

$output = Join-Path $root 'artifacts/release'
New-Item -ItemType Directory -Force -Path $output | Out-Null
$manifestPath = Join-Path $output 'update-manifest.json'
$manifest | ConvertTo-Json -Depth 4 | Set-Content -Encoding utf8 $manifestPath

$signingKey = Join-Path $root 'secrets/manifest-signing-key.b64'
if (-not (Test-Path $signingKey)) { throw "signing key not found: $signingKey" }
$xtask = Join-Path $root 'target/release/xtask.exe'
if (-not (Test-Path $xtask)) { throw 'xtask is not built; run cargo build --release' }
& $xtask sign-manifest $manifestPath $signingKey
if ($LASTEXITCODE -ne 0) { throw 'manifest signing failed' }

$tag = "v$Version"
& gh release view $tag 2>$null | Out-Null
if ($LASTEXITCODE -eq 0) {
    & gh release upload $tag $installer $manifestPath "$manifestPath.sig" --clobber
    if ($LASTEXITCODE -ne 0) { throw 'release upload failed' }
} else {
    & gh release create $tag $installer $manifestPath "$manifestPath.sig" --title "Watermelon $Version" --notes $Notes
    if ($LASTEXITCODE -ne 0) { throw 'release creation failed' }
}

Write-Host "Release $tag published"
