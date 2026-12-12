param(
    [string]$Artifacts = '',
    [string]$Config = ''
)

# Resolves, downloads and normalizes the managed toolchain artifacts.
#
# Every component is fetched from its official release channel, verified against
# the digest the project publishes where one exists, extracted and repacked into
# a stable layout: one directory per component with the executables at its root.
# Python wheels are resolved by the real target interpreter, so the published set
# is exactly what the installer can consume offline. The output is a lock file:
# it records what was published and is the input of the manifest publisher.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrEmpty($Config)) { $Config = Join-Path $PSScriptRoot 'toolchain-versions.json' }
if ([string]::IsNullOrEmpty($Artifacts)) { $Artifacts = Join-Path $root 'artifacts/toolchain' }
$work = Join-Path $root 'artifacts/work'

Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $Artifacts, $work | Out-Null

$config = Get-Content $Config -Raw | ConvertFrom-Json
$licenses = @{}
foreach ($property in $config.license_overrides.PSObject.Properties) {
    $licenses[$property.Name] = $property.Value
}
$sources = @{}
foreach ($property in $config.source_overrides.PSObject.Properties) {
    $sources[$property.Name] = $property.Value
}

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

function Get-GitHubToken {
    if ($env:GH_TOKEN) { return $env:GH_TOKEN }
    if ($env:GITHUB_TOKEN) { return $env:GITHUB_TOKEN }
    $gh = Get-Command gh.exe -ErrorAction SilentlyContinue
    if (-not $gh) {
        foreach ($candidate in @(
            (Join-Path $env:ProgramFiles 'GitHub CLI\gh.exe'),
            (Join-Path $env:LOCALAPPDATA 'Programs\GitHub CLI\gh.exe')
        )) {
            if (Test-Path $candidate) { $gh = Get-Item $candidate; break }
        }
    }
    if ($gh) {
        $token = (& $gh.Source auth token 2>$null)
        if ($LASTEXITCODE -eq 0 -and -not [string]::IsNullOrWhiteSpace($token)) {
            return $token.Trim()
        }
    }
    return $null
}

$script:GitHubToken = Get-GitHubToken
if (-not $script:GitHubToken) {
    Write-Warning 'GitHub token is not available; anonymous API requests are limited to 60 per hour'
}

function Get-Release([string]$Repository) {
    $headers = @{ 'User-Agent' = 'Watermelon-toolchain' }
    if ($script:GitHubToken) { $headers['Authorization'] = "Bearer $($script:GitHubToken)" }
    try {
        return Invoke-RestMethod -Uri "https://api.github.com/repos/$Repository/releases/latest" -Headers $headers
    } catch {
        $status = $null
        if ($_.Exception.Response) { $status = [int]$_.Exception.Response.StatusCode }
        if ($status -eq 403 -or $status -eq 429) {
            throw "GitHub API rejected the request for $Repository (HTTP $status). Anonymous requests are limited to 60 per hour; authenticate with 'gh auth login' or set GH_TOKEN."
        }
        throw
    }
}

function Save-File([string]$Url, [string]$Path) {
    Write-Host "  downloading $Url"
    Invoke-WebRequest -Uri $Url -OutFile $Path -UseBasicParsing
}

function New-StableZip([string]$RootName, [string]$Staging, [string]$Destination) {
    $payload = Join-Path $Staging $RootName
    if (-not (Test-Path $payload)) { throw "payload $RootName is missing in $Staging" }
    if (Test-Path $Destination) { Remove-Item -Force $Destination }
    Compress-Archive -Path $payload -DestinationPath $Destination -CompressionLevel Optimal
}

function Get-Executable([string]$Root, [string]$Name) {
    $found = Get-ChildItem -Path $Root -Recurse -Filter $Name -File | Select-Object -First 1
    if (-not $found) { throw "executable $Name was not found in $Root" }
    return $found.FullName
}

Write-Host 'Resolving Python'
$pythonRelease = Get-Release $config.python.repository
$pythonAsset = $pythonRelease.assets | Where-Object { $_.name -match $config.python.asset_pattern } | Select-Object -First 1
if (-not $pythonAsset) { throw 'no matching Python asset in the latest release' }
$pythonArchive = Join-Path $work $pythonAsset.name
Save-File $pythonAsset.browser_download_url $pythonArchive
$pythonExtract = Join-Path $work 'python-src'
New-Item -ItemType Directory -Force -Path $pythonExtract | Out-Null
& tar.exe -xzf $pythonArchive -C $pythonExtract
if ($LASTEXITCODE -ne 0) { throw 'Python archive extraction failed' }
$pythonStaging = Join-Path $work 'python-stage'
New-Item -ItemType Directory -Force -Path $pythonStaging | Out-Null
Copy-Item -Recurse -Force (Join-Path $pythonExtract 'python') (Join-Path $pythonStaging 'python')
$pythonExe = Join-Path $pythonStaging 'python\python.exe'
if (-not (Test-Path $pythonExe)) { throw 'python.exe is missing after extraction' }
$pythonVersion = (& $pythonExe -c "import platform; print(platform.python_version())").Trim()
$pythonZip = Join-Path $Artifacts 'python.zip'
New-StableZip 'python' $pythonStaging $pythonZip

Write-Host 'Resolving ffmpeg'
$ffmpegArchive = Join-Path $work 'ffmpeg.zip'
Save-File $config.ffmpeg.url $ffmpegArchive
$publishedDigest = (Invoke-WebRequest -Uri $config.ffmpeg.sha256_url -UseBasicParsing).Content.Trim()
$expectedDigest = ($publishedDigest -split '\s+')[0].ToLowerInvariant()
$actualDigest = Get-Sha256 $ffmpegArchive
if ($actualDigest -ne $expectedDigest) { throw "ffmpeg digest mismatch: $actualDigest" }
$ffmpegExtract = Join-Path $work 'ffmpeg-src'
New-Item -ItemType Directory -Force -Path $ffmpegExtract | Out-Null
Expand-Archive -Path $ffmpegArchive -DestinationPath $ffmpegExtract -Force
$ffmpegExe = Get-Executable $ffmpegExtract 'ffmpeg.exe'
$ffprobeExe = Get-Executable $ffmpegExtract 'ffprobe.exe'
$ffmpegStaging = Join-Path $work 'ffmpeg-stage'
$ffmpegPayload = Join-Path $ffmpegStaging 'ffmpeg'
New-Item -ItemType Directory -Force -Path $ffmpegPayload | Out-Null
# The whole directory is copied, not only the two executables: a shared build
# ships runtime DLLs next to them and dropping those would produce a binary that
# starts and then fails on the first decode.
Copy-Item -Path (Join-Path (Split-Path -Parent $ffmpegExe) '*') -Destination $ffmpegPayload -Recurse -Force
$ffmpegVersionLine = (& (Join-Path $ffmpegPayload 'ffmpeg.exe') -version | Select-Object -First 1)
$ffmpegVersion = ([regex]::Match($ffmpegVersionLine, 'ffmpeg version (\S+)')).Groups[1].Value
$ffmpegZip = Join-Path $Artifacts 'ffmpeg.zip'
New-StableZip 'ffmpeg' $ffmpegStaging $ffmpegZip

Write-Host 'Resolving Deno'
$denoRelease = Get-Release $config.deno.repository
$denoAsset = $denoRelease.assets | Where-Object { $_.name -eq $config.deno.asset } | Select-Object -First 1
if (-not $denoAsset) { throw 'no matching Deno asset in the latest release' }
$denoArchive = Join-Path $work $denoAsset.name
Save-File $denoAsset.browser_download_url $denoArchive
$denoExtract = Join-Path $work 'deno-src'
New-Item -ItemType Directory -Force -Path $denoExtract | Out-Null
Expand-Archive -Path $denoArchive -DestinationPath $denoExtract -Force
$denoExe = Get-Executable $denoExtract 'deno.exe'
$denoStaging = Join-Path $work 'deno-stage'
$denoPayload = Join-Path $denoStaging 'deno'
New-Item -ItemType Directory -Force -Path $denoPayload | Out-Null
Copy-Item -Path (Join-Path (Split-Path -Parent $denoExe) '*') -Destination $denoPayload -Recurse -Force
$denoVersion = ($denoRelease.tag_name -replace '^v', '')
$denoZip = Join-Path $Artifacts 'deno.zip'
New-StableZip 'deno' $denoStaging $denoZip

Write-Host 'Resolving aria2'
$ariaRelease = Get-Release $config.aria2.repository
$ariaAsset = $ariaRelease.assets | Where-Object { $_.name -like "*$($config.aria2.asset_pattern)*" } | Select-Object -First 1
if (-not $ariaAsset) { throw 'no matching aria2 asset in the latest release' }
$ariaArchive = Join-Path $work $ariaAsset.name
Save-File $ariaAsset.browser_download_url $ariaArchive
$ariaExtract = Join-Path $work 'aria2-src'
New-Item -ItemType Directory -Force -Path $ariaExtract | Out-Null
Expand-Archive -Path $ariaArchive -DestinationPath $ariaExtract -Force
$ariaExe = Get-Executable $ariaExtract 'aria2c.exe'
$ariaStaging = Join-Path $work 'aria2-stage'
$ariaPayload = Join-Path $ariaStaging 'aria2c'
New-Item -ItemType Directory -Force -Path $ariaPayload | Out-Null
Copy-Item -Path (Join-Path (Split-Path -Parent $ariaExe) '*') -Destination $ariaPayload -Recurse -Force
$ariaVersionMatch = [regex]::Match($ariaRelease.tag_name, '(\d+\.\d+\.\d+)')
$ariaVersion = $ariaVersionMatch.Groups[1].Value
if ([string]::IsNullOrEmpty($ariaVersion)) { throw 'cannot derive the aria2 version from the release tag' }
$ariaZip = Join-Path $Artifacts 'aria2.zip'
New-StableZip 'aria2c' $ariaStaging $ariaZip

Write-Host 'Resolving Python wheels'
$wheels = Join-Path $work 'wheels'
New-Item -ItemType Directory -Force -Path $wheels | Out-Null
& $pythonExe -m ensurepip --upgrade 2>$null | Out-Null
& $pythonExe -m pip download --dest $wheels --only-binary=:all: --disable-pip-version-check @($config.requirements)
if ($LASTEXITCODE -ne 0) { throw 'pip download failed' }

$metadataScript = Join-Path $work 'wheel-metadata.py'
@'
import email
import json
import sys
import zipfile
from pathlib import Path

wheels = Path(sys.argv[1])
result = []
for path in sorted(wheels.glob("*.whl")):
    with zipfile.ZipFile(path) as archive:
        metadata = next(
            name for name in archive.namelist() if name.endswith(".dist-info/METADATA")
        )
        message = email.message_from_bytes(archive.read(metadata))
        result.append(
            {
                "id": message["Name"],
                "version": message["Version"],
                "file": path.name,
            }
        )
print(json.dumps(result))
'@ | Set-Content -Encoding utf8 $metadataScript

$metadata = (& $pythonExe $metadataScript $wheels) | ConvertFrom-Json

$components = @(
    [ordered]@{
        id = 'python'
        role = 'python'
        version = $pythonVersion
        file = 'python.zip'
        sha256 = (Get-Sha256 $pythonZip)
        size = (Get-Item $pythonZip).Length
        executable = 'python.exe'
        archive_root = 'python'
        license = $config.python.license
        source_url = $config.python.source_url
    },
    [ordered]@{
        id = 'ffmpeg'
        role = 'ffmpeg'
        version = $ffmpegVersion
        file = 'ffmpeg.zip'
        sha256 = (Get-Sha256 $ffmpegZip)
        size = (Get-Item $ffmpegZip).Length
        executable = 'ffmpeg.exe'
        archive_root = 'ffmpeg'
        license = $config.ffmpeg.license
        source_url = $config.ffmpeg.source_url
    },
    [ordered]@{
        id = 'deno'
        role = 'deno'
        version = $denoVersion
        file = 'deno.zip'
        sha256 = (Get-Sha256 $denoZip)
        size = (Get-Item $denoZip).Length
        executable = 'deno.exe'
        archive_root = 'deno'
        license = $config.deno.license
        source_url = $config.deno.source_url
    },
    [ordered]@{
        id = 'aria2c'
        role = 'aria2c'
        version = $ariaVersion
        file = 'aria2.zip'
        sha256 = (Get-Sha256 $ariaZip)
        size = (Get-Item $ariaZip).Length
        executable = 'aria2c.exe'
        archive_root = 'aria2c'
        license = $config.aria2.license
        source_url = $config.aria2.source_url
    }
)

$packages = @()
foreach ($package in $metadata) {
    $id = $package.id
    if (-not $licenses.ContainsKey($id)) { throw "no license is declared for package $id" }
    if (-not $sources.ContainsKey($id)) { throw "no source url is declared for package $id" }
    $path = Join-Path $wheels $package.file
    $packages += [ordered]@{
        id = $id
        version = $package.version
        file = $package.file
        sha256 = (Get-Sha256 $path)
        size = (Get-Item $path).Length
        license = $licenses[$id]
        source_url = $sources[$id]
    }
    Copy-Item -Force $path (Join-Path $Artifacts $package.file)
}

$lock = [ordered]@{
    created_at = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    python_version = $pythonVersion
    components = $components
    packages = $packages
}

$lockPath = Join-Path $Artifacts 'toolchain-lock.json'
$lock | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 $lockPath
Copy-Item -Force $lockPath (Join-Path $PSScriptRoot 'toolchain-lock.json')

Write-Host "Toolchain lock written to $lockPath"
Write-Host "Artifacts: $Artifacts"
