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
# key kept outside the repository.
#
# Publishing is split in two releases. Every set is uploaded once under an
# immutable tag derived from the content addressed set id, so a set can never
# change after it is published. The stable `toolchain` tag carries only the
# manifest and its signature and acts as a pointer to the newest set. An
# application release therefore never moves the toolchain channel, and an older
# set stays downloadable for rollback and for jobs that already reference it.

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

$resolved = Get-Content $Lock -Raw | ConvertFrom-Json

$ytdlp = $resolved.packages | Where-Object { $_.id -eq 'yt-dlp' } | Select-Object -First 1
if (-not $ytdlp) { throw 'the lock does not contain yt-dlp' }

# The set id identifies the exact content, not only the Python and yt-dlp
# versions: upstream media builds are refreshed daily, so two sets can share
# those versions while containing different bytes. A content fingerprint keeps
# installed sets distinguishable and makes the immutable tag content addressed.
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
$immutableTag = $setId

if ([string]::IsNullOrEmpty($BaseUrl)) {
    $repository = Get-GitHubRepositorySlug $gh
    if (-not $repository) {
        throw 'cannot resolve the repository; authenticate gh or pass -BaseUrl'
    }
    $BaseUrl = "https://github.com/$repository/releases/download/$immutableTag"
}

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
    $exit = Invoke-Native -FilePath 'cargo' -Arguments @('build', '--release', '--manifest-path', 'core/xtask/Cargo.toml')
    if ($exit -ne 0) { throw 'xtask build failed' }
}

$exit = Invoke-Native -FilePath $xtask -Arguments @('sign-manifest', $manifestPath, $SigningKey)
if ($exit -ne 0) { throw 'manifest signing failed' }

Write-Host "Manifest written to $manifestPath"

if (-not $Upload) {
    return
}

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

$existing = Get-GitHubReleaseAssets -Gh $gh -Tag $immutableTag
if ($null -eq $existing) {
    $createArguments = @('release', 'create', $immutableTag) + $artifacts + @(
        '--prerelease',
        '--title', "Toolchain set $setId",
        '--notes', "Immutable managed toolchain set $setId. Verified and signed."
    )
    $result = Invoke-GitHubCommand -Gh $gh -CommandArguments $createArguments
    if ($result.ExitCode -ne 0) { throw "immutable release creation failed: $($result.Output)" }
} else {
    # An existing set is never overwritten. A digest mismatch means the tag
    # already points at different bytes, which must be resolved by a new set,
    # not by mutating a published one.
    foreach ($path in $artifacts) {
        $name = Split-Path -Leaf $path
        $local = Get-Sha256 $path
        if ($existing.ContainsKey($name)) {
            if ($existing[$name] -ne "sha256:$local") {
                throw "immutable release $immutableTag already has a different $name"
            }
            continue
        }
        $result = Invoke-GitHubCommand -Gh $gh -CommandArguments @('release', 'upload', $immutableTag, $path)
        if ($result.ExitCode -ne 0) { throw "artifact upload failed: $name" }
    }
}

# The pointer release is mutable by design. It carries only the manifest and
# its signature, so the application always reads the newest signed set from a
# stable URL while the set itself stays immutable. Assets left by an earlier
# layout are removed, so the pointer cannot be mistaken for a set.
$pointer = Get-GitHubReleaseAssets -Gh $gh -Tag $Tag
if ($null -ne $pointer) {
    foreach ($name in $pointer.Keys) {
        if ($name -eq 'toolchain-manifest.json' -or $name -eq 'toolchain-manifest.json.sig') {
            continue
        }
        $result = Invoke-GitHubCommand -Gh $gh -CommandArguments @(
            'release', 'delete-asset', $Tag, $name, '--yes'
        )
        if ($result.ExitCode -ne 0) { throw "pointer cleanup failed for $name" }
    }
    $result = Invoke-GitHubCommand -Gh $gh -CommandArguments @(
        'release', 'upload', $Tag, $manifestPath, "$manifestPath.sig", '--clobber'
    )
    if ($result.ExitCode -ne 0) { throw 'pointer manifest upload failed' }
    $result = Invoke-GitHubCommand -Gh $gh -CommandArguments @(
        'release', 'edit', $Tag,
        '--prerelease',
        '--title', "Toolchain $setId",
        '--notes', "Points at the immutable toolchain set $setId."
    )
    if ($result.ExitCode -ne 0) { throw 'pointer release update failed' }
} else {
    $result = Invoke-GitHubCommand -Gh $gh -CommandArguments @(
        'release', 'create', $Tag,
        $manifestPath, "$manifestPath.sig",
        '--prerelease',
        '--title', "Toolchain $setId",
        '--notes', "Points at the immutable toolchain set $setId."
    )
    if ($result.ExitCode -ne 0) { throw 'pointer release creation failed' }
}

Write-Host "Toolchain set $setId published under $immutableTag"
Write-Host "Pointer $Tag updated"
