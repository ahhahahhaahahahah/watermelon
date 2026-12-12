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
. (Join-Path $PSScriptRoot 'common.ps1')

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

$gh = Resolve-GitHubCli
$repository = Get-GitHubRepositorySlug $gh
if (-not $repository) {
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
Write-JsonFile -Path $manifestPath -Value $manifest -Depth 4

$signingKey = Join-Path $root 'secrets/manifest-signing-key.b64'
if (-not (Test-Path $signingKey)) { throw "signing key not found: $signingKey" }
$xtask = Join-Path $root 'target/release/xtask.exe'
if (-not (Test-Path $xtask)) { throw 'xtask is not built; run cargo build --release' }
& $xtask sign-manifest $manifestPath $signingKey
if ($LASTEXITCODE -ne 0) { throw 'manifest signing failed' }

$tag = "v$Version"
if (Test-GitHubRelease -Gh $gh -Tag $tag) {
    $upload = Invoke-GitHubCommand -Gh $gh -CommandArguments @('release', 'upload', $tag, $installer, $manifestPath, "$manifestPath.sig", '--clobber')
    if ($upload.ExitCode -ne 0) { throw "release upload failed: $($upload.Output)" }
    $edit = Invoke-GitHubCommand -Gh $gh -CommandArguments @('release', 'edit', $tag, '--latest')
    if ($edit.ExitCode -ne 0) { throw "release latest flag failed: $($edit.Output)" }
} else {
    $create = Invoke-GitHubCommand -Gh $gh -CommandArguments @('release', 'create', $tag, $installer, $manifestPath, "$manifestPath.sig", '--title', "Watermelon $Version", '--notes', $Notes, '--latest')
    if ($create.ExitCode -ne 0) { throw "release creation failed: $($create.Output)" }
}

Write-Host "Release $tag published"
