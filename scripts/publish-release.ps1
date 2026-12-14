param(
    [string]$Version = '',
    [string]$Notes = '',
    [switch]$SkipBuild
)

# Publishes an application release.
#
# Every release is immutable: the tag is derived from the workspace version and
# a tag that already exists is never overwritten. The installer is built from
# the current sources, hashed, described by a signed update manifest and
# uploaded together with that manifest. The release is marked latest, which is
# where the application looks for updates.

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

$tag = "v$Version"
$gh = Resolve-GitHubCli
$repository = Get-GitHubRepositorySlug $gh
if (-not $repository) {
    throw 'cannot resolve the repository; authenticate gh first'
}
if (Test-GitHubRelease -Gh $gh -Tag $tag) {
    throw "release $tag already exists; bump the workspace version before publishing"
}

# The tag must point at the commit the installer was built from. A tag created
# by `gh release create` without a target lands on the remote branch head, which
# is the previous release when the current commit was not pushed yet.
$commitResult = Invoke-NativeOutput -FilePath 'git' -Arguments @('rev-parse', 'HEAD')
if ($commitResult.ExitCode -ne 0) {
    throw 'cannot read the current commit'
}
$commit = (($commitResult.Output | Out-String).Trim())
$remoteResult = Invoke-NativeOutput -FilePath 'git' -Arguments @('ls-remote', '--heads', 'origin', 'main')
if ($remoteResult.ExitCode -ne 0) {
    throw 'cannot read origin/main'
}
$remoteLine = (($remoteResult.Output | Out-String).Trim())
$remoteCommit = ($remoteLine -split "\s+")[0]
if ($remoteCommit -ne $commit) {
    throw "origin/main is $remoteCommit but the release commit is $commit; push main before publishing"
}
$localTag = Invoke-NativeOutput -FilePath 'git' -Arguments @('rev-parse', '--verify', '--quiet', "refs/tags/$tag")
if ($localTag.ExitCode -eq 0) {
    throw "local tag $tag already exists; delete it before publishing"
}

if (-not $SkipBuild) {
    & (Join-Path $PSScriptRoot 'build.ps1') -Version $Version
}

$installer = Join-Path $root "dist/Watermelon-$Version-Setup.exe"
if (-not (Test-Path $installer)) { throw "installer not found: $installer" }

$fileName = Split-Path -Leaf $installer
$manifest = [ordered]@{
    format = 1
    version = $Version
    url = "https://github.com/$repository/releases/download/$tag/$fileName"
    sha256 = (Get-Sha256 $installer)
    size = (Get-Item $installer).Length
    notes = $Notes
}

$output = Join-Path $root 'artifacts/release'
New-Item -ItemType Directory -Force -Path $output | Out-Null
$manifestPath = Join-Path $output 'update-manifest.json'
Write-JsonFile -Path $manifestPath -Value $manifest -Depth 4

# Release notes travel as a UTF-8 file. A multiline string passed to a native
# argument is re-quoted by PowerShell and arrives as one malformed argument, so
# the CLI never sees the note body.
$notesPath = Join-Path $output 'release-notes.md'
$notesEncoding = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($notesPath, $Notes, $notesEncoding)

$signingKey = Join-Path $root 'secrets/manifest-signing-key.b64'
if (-not (Test-Path $signingKey)) { throw "signing key not found: $signingKey" }
$xtask = Join-Path $root 'target/release/xtask.exe'
if (-not (Test-Path $xtask)) { throw 'xtask is not built; run cargo build --release' }
& $xtask sign-manifest $manifestPath $signingKey
if ($LASTEXITCODE -ne 0) { throw 'manifest signing failed' }

$create = Invoke-GitHubCommand -Gh $gh -CommandArguments @(
    'release', 'create', $tag, $installer, $manifestPath, "$manifestPath.sig",
    '--title', "Watermelon $Version", '--notes-file', $notesPath, '--latest',
    '--target', $commit
) -IncludeError
if ($create.ExitCode -ne 0) { throw "release creation failed: $($create.Output)" }

Write-Host "Release $tag published"
