param(
    [switch]$SkipInstaller,
    [string]$Repository = '',
    [string]$Version = ''
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'common.ps1')
$dist = Join-Path $root 'dist'
$publish = Join-Path $dist 'app'

if ([string]::IsNullOrEmpty($Version)) {
    $cargo = Get-Content (Join-Path $root 'Cargo.toml') -Raw
    $workspace = [regex]::Match($cargo, '(?ms)\[workspace\.package\](.*?)(\r?\n\[|\z)')
    $versionMatch = [regex]::Match($workspace.Groups[1].Value, 'version\s*=\s*"([^"]+)"')
    if (-not $versionMatch.Success) { throw 'cannot read the workspace version' }
    $Version = $versionMatch.Groups[1].Value
}
Write-Host "Application version: $Version"

$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (Test-Path (Join-Path $cargoBin 'cargo.exe')) {
    $env:PATH = "$cargoBin;$env:PATH"
}

# The release channel is baked into the binary at compile time. It is resolved
# once here so a published build always points at the repository that produced
# it, and the verification step below refuses to ship without it.
if ([string]::IsNullOrEmpty($Repository)) {
    $gh = Find-GitHubCli
    if ($gh) {
        $resolved = Get-GitHubRepositorySlug $gh
        if ($resolved) {
            $Repository = $resolved
        }
    }
}
if ([string]::IsNullOrEmpty($Repository)) {
    $Repository = 'watermelon-downloader/watermelon'
    Write-Warning "the release repository is unknown; building against the development channel $Repository"
}
$env:WATERMELON_REPOSITORY = $Repository
Write-Host "Release channel: $Repository"

Write-Host 'Building Rust core (release)'
Push-Location $root
try {
    $exit = Invoke-Native -FilePath 'cargo' -Arguments @('build', '--release')
    if ($exit -ne 0) { throw 'cargo build failed' }
} finally {
    Pop-Location
}

Write-Host 'Verifying release configuration'
$exit = Invoke-Native -FilePath (Join-Path $root 'target/release/xtask.exe') -Arguments @('verify-config', '--require-repository')
if ($exit -ne 0) { throw 'release configuration is invalid' }

Write-Host 'Publishing desktop application'
if (Test-Path $publish) { Remove-Item -Recurse -Force $publish }
$publishArguments = @(
    'publish',
    (Join-Path $root 'desktop/src/Watermelon.Desktop/Watermelon.Desktop.csproj'),
    '-c', 'Release',
    '-r', 'win-x64',
    '--self-contained', 'true',
    '-p:PublishSingleFile=true',
    '-p:IncludeNativeLibrariesForSelfExtract=true',
    '-p:DebugType=none',
    "-p:Version=$Version",
    '-o', $publish
)
$exit = Invoke-Native -FilePath 'dotnet' -Arguments $publishArguments
if ($exit -ne 0) { throw 'dotnet publish failed' }

Write-Host 'Copying core binaries'
Copy-Item (Join-Path $root 'target/release/watermelon-daemon.exe') $publish -Force
Copy-Item (Join-Path $root 'target/release/watermelon-cli.exe') $publish -Force

# Native symbol files from SkiaSharp and HarfBuzz are not needed at runtime.
Get-ChildItem -Path $publish -Filter '*.pdb' -Recurse | Remove-Item -Force -ErrorAction SilentlyContinue

Write-Host 'Generating third party notices'
& (Join-Path $PSScriptRoot 'notices.ps1')

Write-Host 'Copying legal files'
Copy-Item (Join-Path $root 'LICENSE') $publish -Force
Copy-Item (Join-Path $root 'THIRD-PARTY-NOTICES.md') $publish -Force

if (-not $SkipInstaller) {
    $isccPath = $null
    $command = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if ($command) { $isccPath = $command.Source }
    if (-not $isccPath) {
        $candidates = @(
            (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
            'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
            'C:\Program Files\Inno Setup 6\ISCC.exe'
        )
        foreach ($candidate in $candidates) {
            if (Test-Path $candidate) { $isccPath = $candidate; break }
        }
    }
    if (-not $isccPath) {
        throw 'Inno Setup 6 is required to build the installer'
    }
    Write-Host "Building installer with $isccPath"
    $issPath = Join-Path $root 'installer/watermelon.iss'
    $exit = Invoke-Native -FilePath $isccPath -Arguments @("/DAppVersion=$Version", $issPath)
    if ($exit -ne 0) { throw 'installer build failed' }
}

Write-Host "Distribution ready: $dist"
