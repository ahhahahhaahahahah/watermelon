param(
    [string]$Lock = '',
    [string]$Output = '',
    [string]$SigningKey = '',
    [string]$BaseUrl = '',
    [switch]$Upload,
    [string]$Tag = 'toolchain'
)

# Builds the signed toolchain manifest from a published lock file.
#
# The manifest is the only document the application trusts: it carries the exact
# artifact URLs, digests, sizes and licenses, and it is signed with the Ed25519
# key kept outside the repository. Uploading publishes the artifacts and the
# signature next to the manifest under the toolchain tag.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'common.ps1')
if ([string]::IsNullOrEmpty($Lock)) { $Lock = Join-Path $PSScriptRoot 'toolchain-lock.json' }
if ([string]::IsNullOrEmpty($Output)) { $Output = Join-Path $root 'artifacts/manifest' }
if ([string]::IsNullOrEmpty($SigningKey)) { $SigningKey = Join-Path $root 'secrets/manifest-signing-key.b64' }

if (-not (Test-Path $Lock)) { throw "toolchain lock not found: $Lock" }
if (-not (Test-Path $SigningKey)) { throw "signing key not found: $SigningKey" }
$gh = $null
if ([string]::IsNullOrEmpty($BaseUrl) -or $Upload) {
    $gh = Resolve-GitHubCli
}
if ([string]::IsNullOrEmpty($BaseUrl)) {
    $repository = Get-GitHubRepositorySlug $gh
    if (-not $repository) {
        throw 'cannot resolve the repository; authenticate gh or pass -BaseUrl'
    }
    $BaseUrl = "https://github.com/$repository/releases/download/$Tag"
}

$resolved = Get-Content $Lock -Raw | ConvertFrom-Json

$ytdlp = $resolved.packages | Where-Object { $_.id -eq 'yt-dlp' } | Select-Object -First 1
if (-not $ytdlp) { throw 'the lock does not contain yt-dlp' }

# The set id identifies the exact content, not only the Python and yt-dlp
# versions: upstream media builds are refreshed daily, so two sets can share
# those versions while containing different bytes. A content fingerprint keeps
# installed sets distinguishable.
$fingerprintSource = (@(
    foreach ($component in $resolved.components) {
        "$($component.id)|$($component.version)|$($component.sha256)"
    }
    foreach ($package in $resolved.packages) {
        "$($package.id)|$($package.version)|$($package.sha256)"
    }
) -join "`n")
$sha = [System.Security.Cryptography.SHA256]::Create()
$fingerprintHash = $sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($fingerprintSource))
$fingerprint = ([System.BitConverter]::ToString($fingerprintHash) -replace '-', '').ToLowerInvariant().Substring(0, 12)
$setId = "toolchain-$($resolved.python_version)-ytdlp-$($ytdlp.version)-$fingerprint"

$components = @()
foreach ($component in $resolved.components) {
    $components += [ordered]@{
        id = $component.id
        role = $component.role
        version = $component.version
        kind = 'zip'
        url = "$BaseUrl/$($component.file)"
        sha256 = $component.sha256
        size = $component.size
        executable = $component.executable
        archive_root = $component.archive_root
        license = $component.license
        source_url = $component.source_url
    }
}

$packages = @()
$install = @()
foreach ($package in $resolved.packages) {
    $packages += [ordered]@{
        id = $package.id
        version = $package.version
        file = $package.file
        url = "$BaseUrl/$($package.file)"
        sha256 = $package.sha256
        license = $package.license
        source_url = $package.source_url
    }
    $install += "$($package.id)==$($package.version)"
}

$manifest = [ordered]@{
    format = 1
    set_id = $setId
    created_at = $resolved.created_at
    components = $components
    python_packages = $packages
    python_install = $install
}

New-Item -ItemType Directory -Force -Path $Output | Out-Null
$manifestPath = Join-Path $Output 'toolchain-manifest.json'
Write-JsonFile -Path $manifestPath -Value $manifest -Depth 10

$xtask = Join-Path $root 'target/release/xtask.exe'
if (-not (Test-Path $xtask)) {
    Push-Location $root
    try {
        cargo build --release --manifest-path core/xtask/Cargo.toml
        if ($LASTEXITCODE -ne 0) { throw 'xtask build failed' }
    } finally {
        Pop-Location
    }
}

& $xtask sign-manifest $manifestPath $SigningKey
if ($LASTEXITCODE -ne 0) { throw 'manifest signing failed' }

Write-Host "Manifest written to $manifestPath"

if ($Upload) {
    $artifacts = @()
    foreach ($component in $resolved.components) {
        $path = Join-Path (Join-Path $root 'artifacts/toolchain') $component.file
        if (-not (Test-Path $path)) { throw "artifact is missing: $path" }
        $artifacts += $path
    }
    foreach ($package in $resolved.packages) {
        $path = Join-Path (Join-Path $root 'artifacts/toolchain') $package.file
        if (-not (Test-Path $path)) { throw "artifact is missing: $path" }
        $artifacts += $path
    }
    $artifacts += $manifestPath
    $artifacts += "$manifestPath.sig"
    $artifacts += $Lock

    if (Test-GitHubRelease -Gh $gh -Tag $Tag) {
        & $gh release upload $Tag @artifacts --clobber
        if ($LASTEXITCODE -ne 0) { throw 'release upload failed' }
    } else {
        & $gh release create $Tag @artifacts --prerelease --title "Toolchain $setId" --notes "Managed toolchain $setId. Verified and signed."
        if ($LASTEXITCODE -ne 0) { throw 'release creation failed' }
    }
    Write-Host "Toolchain published under tag $Tag"
}
