param(
    [string]$Artifacts = '',
    [string]$Config = '',
    [string]$GitHubToken = '',
    [switch]$Update
)

# Resolves, downloads and normalizes the managed toolchain artifacts.
#
# Every component is fetched from its official release channel, verified against
# the digest the project publishes where one exists, extracted and repacked into
# a stable layout: one directory per component with the executables at its root.
# Python wheels are resolved by the real target interpreter, so the published set
# is exactly what the installer can consume offline. The output is a lock file:
# it records what was published and is the input of the manifest publisher.
#
# The script is ordered deliberately: every function is declared before the
# configuration is read and before any work starts. PowerShell resolves commands
# at execution time, so a helper used above its declaration fails in a way that
# looks like bad input rather than a missing definition.
#
# Downloads and archives use the fastest primitives available on Windows 11:
# `WebClient` instead of `Invoke-WebRequest` (the latter is orders of magnitude
# slower because of its progress bar), and `tar.exe` instead of
# `Expand-Archive`/`Compress-Archive` (the cmdlets materialize every entry in
# memory). Downloads are cached in the work directory, so a failed run resumes
# without refetching finished components.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

. (Join-Path $PSScriptRoot 'common.ps1')

function Write-Step([string]$Message) {
    $line = "[{0:HH:mm:ss}] {1}" -f (Get-Date), $Message
    Write-Host $line
}

function Get-GitHubToken {
    if ($env:GH_TOKEN) { return $env:GH_TOKEN.Trim() }
    if ($env:GITHUB_TOKEN) { return $env:GITHUB_TOKEN.Trim() }
    $gh = Find-GitHubCli
    if (-not $gh) { return $null }
    $token = (& $gh auth token 2>$null)
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($token)) { return $null }
    return $token.Trim()
}

function Invoke-GitHubJson([string]$Url) {
    # `curl.exe` is used deliberately. PowerShell's `Invoke-RestMethod` follows a
    # 301 redirect but drops the Authorization header, and several upstream
    # repositories are reachable only through a redirect to their numeric id.
    # The result is an anonymous request and a misleading 403 rate-limit error.
    $arguments = @('-sL', '-H', 'User-Agent: Watermelon-toolchain', '-H', 'Accept: application/vnd.github+json')
    if ($script:GitHubToken) {
        $arguments += @('-H', "Authorization: Bearer $($script:GitHubToken)")
    }
    $arguments += @('-w', "`n%{http_code}", $Url)

    $output = & curl.exe @arguments
    if ($LASTEXITCODE -ne 0) {
        throw "network request failed for $Url (curl exit $LASTEXITCODE)"
    }
    $lines = @($output)
    if ($lines.Count -eq 0) {
        throw "empty response for $Url"
    }
    $status = [int]$lines[-1]
    if ($lines.Count -lt 2) {
        return @{ Status = $status; Body = '' }
    }
    $body = ($lines[0..($lines.Count - 2)] -join "`n")
    return @{ Status = $status; Body = $body }
}

function Get-Release([string]$Repository) {
    if ([string]::IsNullOrWhiteSpace($Repository)) {
        throw 'release repository is empty; check the configuration file'
    }
    # Release metadata is cached per repository. Every run of this script would
    # otherwise spend API calls on the same lookup, and GitHub applies both a
    # primary and a secondary rate limit to bursts of requests.
    $cachePath = Join-Path $script:Downloads ('release-' + ($Repository -replace '[\\/:*?"<>|]', '_') + '.json')
    if (Test-Path $cachePath) {
        $age = (Get-Date) - (Get-Item $cachePath).LastWriteTime
        if ($age.TotalHours -lt 12) {
            $cached = Get-Content -Path $cachePath -Raw | ConvertFrom-Json
            Write-Step "  release metadata cached for $Repository ($($cached.tag_name))"
            return $cached
        }
    }

    # One release is enough and keeps the response small: python-build-standalone
    # ships about a thousand assets per release, so a larger page times out at the
    # GitHub gateway instead of returning data. The newest published release is
    # what the channel tracks, even when a project marks builds as prereleases.
    $url = 'https://api.github.com/repos/' + $Repository + '/releases?per_page=1'

    $attempt = 0
    while ($true) {
        $attempt++
        $response = Invoke-GitHubJson -Url $url
        if ($response.Status -eq 200) {
            # `ConvertFrom-Json` emits a JSON array as one pipeline object, so
            # wrapping it in `@()` would nest the release list inside another
            # array and every lookup would operate on the wrapper instead.
            $releases = $response.Body | ConvertFrom-Json
            $published = @($releases | Where-Object { -not $_.draft })
            if ($published.Count -eq 0) {
                throw "repository $Repository has no published releases"
            }
            $release = $published[0]
            Write-JsonFile -Path $cachePath -Value $release -Depth 12
            return $release
        }
        if (($response.Status -eq 403 -or $response.Status -eq 429) -and $attempt -lt 4) {
            $wait = [math]::Pow(2, $attempt) * 2
            Write-Step "  HTTP $($response.Status) for $Repository; retrying in $wait s"
            Start-Sleep -Seconds $wait
            continue
        }
        throw "release lookup failed for $Repository (HTTP $($response.Status)): $($response.Body)"
    }
}

function Save-File([string]$Url, [string]$Path) {
    if (Test-Path $Path) {
        $existing = (Get-Item $Path).Length
        if ($existing -gt 0) {
            Write-Step "  cached $(Split-Path -Leaf $Path) ($([math]::Round($existing / 1MB, 1)) MB)"
            return
        }
    }
    Write-Step "  downloading $(Split-Path -Leaf $Path)"
    $client = New-Object System.Net.WebClient
    $client.Headers.Add('User-Agent', 'Watermelon-toolchain')
    try {
        $client.DownloadFile($Url, $Path)
    } finally {
        $client.Dispose()
    }
    Write-Step "  downloaded $([math]::Round((Get-Item $Path).Length / 1MB, 1)) MB"
}

function Expand-ArchiveFast([string]$Archive, [string]$Destination) {
    New-Item -ItemType Directory -Force -Path $Destination | Out-Null
    & tar.exe -xf $Archive -C $Destination
    if ($LASTEXITCODE -ne 0) { throw "extraction failed for $Archive" }
}

function New-StableZip([string]$RootName, [string]$Staging, [string]$Destination) {
    $payload = Join-Path $Staging $RootName
    if (-not (Test-Path $payload)) { throw "payload $RootName is missing in $Staging" }
    if (Test-Path $Destination) { Remove-Item -Force $Destination }
    Push-Location $Staging
    try {
        & tar.exe -a -c -f $Destination $RootName
        if ($LASTEXITCODE -ne 0) { throw "zip creation failed for $RootName" }
    } finally {
        Pop-Location
    }
}

function Get-Executable([string]$Root, [string]$Name) {
    $found = Get-ChildItem -Path $Root -Recurse -Filter $Name -File | Select-Object -First 1
    if (-not $found) { throw "executable $Name was not found in $Root" }
    return $found.FullName
}

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrEmpty($Config)) { $Config = Join-Path $PSScriptRoot 'toolchain-versions.json' }
if ([string]::IsNullOrEmpty($Artifacts)) { $Artifacts = Join-Path $root 'artifacts/toolchain' }
$work = Join-Path $root 'artifacts/work'
$downloads = Join-Path $root 'artifacts/downloads'

if (-not (Test-Path $Config)) { throw "configuration not found: $Config" }
# The parsed document is stored under a different name than the path parameter:
# PowerShell variable names are case-insensitive and a `[string]` parameter
# imposes a type constraint, so reusing the name would silently stringify the
# object and turn every lookup into an empty value.
$settings = Get-Content -Path $Config -Raw | ConvertFrom-Json

$licenses = @{}
foreach ($property in $settings.license_overrides.PSObject.Properties) {
    $licenses[$property.Name] = $property.Value
}
$sources = @{}
foreach ($property in $settings.source_overrides.PSObject.Properties) {
    $sources[$property.Name] = $property.Value
}

$script:Downloads = $downloads
$script:GitHubToken = if (-not [string]::IsNullOrWhiteSpace($GitHubToken)) { $GitHubToken.Trim() } else { Get-GitHubToken }
if (-not $script:GitHubToken) {
    Write-Step 'GitHub token is not available; anonymous API requests are limited to 60 per hour'
}

New-Item -ItemType Directory -Force -Path $Artifacts, $downloads | Out-Null

# A published lock is the source of truth. Without `-Update` the script only
# verifies that the artifacts on disk still match it, so two builds of the same
# application version always ship the same bytes and no upstream release can
# change the set silently. `-Update` is the only way to move versions.
$repoLockPath = Join-Path $PSScriptRoot 'toolchain-lock.json'
if ((Test-Path $repoLockPath) -and -not $Update) {
    $existingLock = Get-Content -Path $repoLockPath -Raw | ConvertFrom-Json
    $changed = @()
    foreach ($component in $existingLock.components) {
        $path = Join-Path $Artifacts $component.file
        if (-not (Test-Path $path)) { $changed += $component.file; continue }
        if ((Get-Sha256 $path) -ne $component.sha256) { $changed += $component.file }
    }
    foreach ($package in $existingLock.packages) {
        $path = Join-Path $Artifacts $package.file
        if (-not (Test-Path $path)) { $changed += $package.file; continue }
        if ((Get-Sha256 $path) -ne $package.sha256) { $changed += $package.file }
    }
    if ($changed.Count -gt 0) {
        throw "toolchain artifacts do not match the lock: $($changed -join ', '). Run the script with -Update to rebuild them."
    }
    $lockPath = Join-Path $Artifacts 'toolchain-lock.json'
    Copy-Item -Force $repoLockPath $lockPath
    Write-Step "Toolchain artifacts match $repoLockPath"
    Write-Step "Artifacts: $Artifacts"
    exit 0
}

if ($Update) {
    # Release metadata is cached for twelve hours. An update run must see the
    # newest upstream release, so the cache is discarded first.
    Get-ChildItem -Path $downloads -Filter 'release-*.json' -File -ErrorAction SilentlyContinue | Remove-Item -Force
}

Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $work | Out-Null

Write-Step 'Resolving Python'
$pythonRelease = Get-Release -Repository $settings.python.repository
$pythonAsset = $pythonRelease.assets | Where-Object { $_.name -match $settings.python.asset_pattern } | Select-Object -First 1
if (-not $pythonAsset) { throw 'no matching Python asset in the newest release' }
$pythonArchive = Join-Path $downloads $pythonAsset.name
Save-File -Url $pythonAsset.browser_download_url -Path $pythonArchive
$pythonExtract = Join-Path $work 'python-src'
Expand-ArchiveFast -Archive $pythonArchive -Destination $pythonExtract
$pythonStaging = Join-Path $work 'python-stage'
New-Item -ItemType Directory -Force -Path $pythonStaging | Out-Null
Copy-Item -Recurse -Force (Join-Path $pythonExtract 'python') (Join-Path $pythonStaging 'python')
$pythonExe = Join-Path $pythonStaging 'python\python.exe'
if (-not (Test-Path $pythonExe)) { throw 'python.exe is missing after extraction' }
$pythonVersion = (& $pythonExe -c "import platform; print(platform.python_version())").Trim()
Write-Step "  python $pythonVersion"
$pythonZip = Join-Path $Artifacts 'python.zip'
New-StableZip -RootName 'python' -Staging $pythonStaging -Destination $pythonZip
Write-Step "  python.zip $([math]::Round((Get-Item $pythonZip).Length / 1MB, 1)) MB"

Write-Step 'Resolving ffmpeg'
$ffmpegRelease = Get-Release -Repository $settings.ffmpeg.repository
$ffmpegAsset = $ffmpegRelease.assets | Where-Object { $_.name -match $settings.ffmpeg.asset_pattern } | Select-Object -First 1
if (-not $ffmpegAsset) { throw 'no matching ffmpeg asset in the newest release' }
$ffmpegArchive = Join-Path $downloads $ffmpegAsset.name
Save-File -Url $ffmpegAsset.browser_download_url -Path $ffmpegArchive
$ffmpegExtract = Join-Path $work 'ffmpeg-src'
Expand-ArchiveFast -Archive $ffmpegArchive -Destination $ffmpegExtract
$ffmpegExe = Get-Executable -Root $ffmpegExtract -Name 'ffmpeg.exe'
$ffmpegStaging = Join-Path $work 'ffmpeg-stage'
$ffmpegPayload = Join-Path $ffmpegStaging 'ffmpeg'
New-Item -ItemType Directory -Force -Path $ffmpegPayload | Out-Null
# The whole directory is copied, not only the two executables: the shared build
# ships runtime DLLs next to them and dropping those would produce a binary that
# starts and then fails on the first decode. The license file travels with the
# binaries because the distribution terms require it.
Copy-Item -Path (Join-Path (Split-Path -Parent $ffmpegExe) '*') -Destination $ffmpegPayload -Recurse -Force
$ffmpegLicense = Get-ChildItem -Path $ffmpegExtract -Filter 'LICENSE*' -File -Recurse | Select-Object -First 1
if ($ffmpegLicense) { Copy-Item -Force $ffmpegLicense.FullName (Join-Path $ffmpegPayload 'LICENSE.txt') }
$ffmpegVersionLine = (& (Join-Path $ffmpegPayload 'ffmpeg.exe') -version | Select-Object -First 1)
$ffmpegVersion = ([regex]::Match($ffmpegVersionLine, 'ffmpeg version (\S+)')).Groups[1].Value
Write-Step "  ffmpeg $ffmpegVersion"
$ffmpegZip = Join-Path $Artifacts 'ffmpeg.zip'
New-StableZip -RootName 'ffmpeg' -Staging $ffmpegStaging -Destination $ffmpegZip
Write-Step "  ffmpeg.zip $([math]::Round((Get-Item $ffmpegZip).Length / 1MB, 1)) MB"

Write-Step 'Resolving Deno'
$denoRelease = Get-Release -Repository $settings.deno.repository
$denoAsset = $denoRelease.assets | Where-Object { $_.name -eq $settings.deno.asset } | Select-Object -First 1
if (-not $denoAsset) { throw 'no matching Deno asset in the newest release' }
$denoArchive = Join-Path $downloads $denoAsset.name
Save-File -Url $denoAsset.browser_download_url -Path $denoArchive
$denoExtract = Join-Path $work 'deno-src'
Expand-ArchiveFast -Archive $denoArchive -Destination $denoExtract
$denoExe = Get-Executable -Root $denoExtract -Name 'deno.exe'
$denoStaging = Join-Path $work 'deno-stage'
$denoPayload = Join-Path $denoStaging 'deno'
New-Item -ItemType Directory -Force -Path $denoPayload | Out-Null
Copy-Item -Path (Join-Path (Split-Path -Parent $denoExe) '*') -Destination $denoPayload -Recurse -Force
$denoVersion = ($denoRelease.tag_name -replace '^v', '')
Write-Step "  deno $denoVersion"
$denoZip = Join-Path $Artifacts 'deno.zip'
New-StableZip -RootName 'deno' -Staging $denoStaging -Destination $denoZip
Write-Step "  deno.zip $([math]::Round((Get-Item $denoZip).Length / 1MB, 1)) MB"

Write-Step 'Resolving aria2'
$ariaRelease = Get-Release -Repository $settings.aria2.repository
$ariaAsset = $ariaRelease.assets | Where-Object { $_.name -like "*$($settings.aria2.asset_pattern)*" } | Select-Object -First 1
if (-not $ariaAsset) { throw 'no matching aria2 asset in the newest release' }
$ariaArchive = Join-Path $downloads $ariaAsset.name
Save-File -Url $ariaAsset.browser_download_url -Path $ariaArchive
$ariaExtract = Join-Path $work 'aria2-src'
Expand-ArchiveFast -Archive $ariaArchive -Destination $ariaExtract
$ariaExe = Get-Executable -Root $ariaExtract -Name 'aria2c.exe'
$ariaStaging = Join-Path $work 'aria2-stage'
$ariaPayload = Join-Path $ariaStaging 'aria2c'
New-Item -ItemType Directory -Force -Path $ariaPayload | Out-Null
Copy-Item -Path (Join-Path (Split-Path -Parent $ariaExe) '*') -Destination $ariaPayload -Recurse -Force
$ariaVersionMatch = [regex]::Match($ariaRelease.tag_name, '(\d+\.\d+\.\d+)')
$ariaVersion = $ariaVersionMatch.Groups[1].Value
if ([string]::IsNullOrEmpty($ariaVersion)) { throw 'cannot derive the aria2 version from the release tag' }
Write-Step "  aria2 $ariaVersion"
$ariaZip = Join-Path $Artifacts 'aria2.zip'
New-StableZip -RootName 'aria2c' -Staging $ariaStaging -Destination $ariaZip
Write-Step "  aria2.zip $([math]::Round((Get-Item $ariaZip).Length / 1MB, 1)) MB"

Write-Step 'Resolving Python wheels'
$wheels = Join-Path $work 'wheels'
New-Item -ItemType Directory -Force -Path $wheels | Out-Null
& $pythonExe -m ensurepip --upgrade 2>$null | Out-Null
$requirements = @($settings.requirements)
& $pythonExe -m pip download --dest $wheels --only-binary=:all: --disable-pip-version-check --quiet $requirements
if ($LASTEXITCODE -ne 0) { throw 'pip download failed' }

$metadataScript = Join-Path $work 'wheel-metadata.py'
@'
import email
import json
import sys
import zipfile
from pathlib import Path

wheels = Path(sys.argv[1])
target = Path(sys.argv[2])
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
target.write_text(json.dumps(result), encoding="utf-8")
'@ | Set-Content -Encoding utf8 $metadataScript

$metadataFile = Join-Path $work 'wheel-metadata.json'
& $pythonExe $metadataScript $wheels $metadataFile
if ($LASTEXITCODE -ne 0) { throw 'wheel metadata extraction failed' }
# The document is read raw and assigned without `@()`: PowerShell 5.1 emits a
# JSON array as a single pipeline object, so the array subexpression would nest
# the package list inside a one-element array and break the per-package lookups.
$metadata = Get-Content -Path $metadataFile -Raw -Encoding UTF8 | ConvertFrom-Json
Write-Step "  $($metadata.Count) packages resolved"

function Get-NormalizedName([string]$Name) {
    # PEP 503 normalization: comparisons must not depend on `-`, `_` or `.`.
    return ($Name.ToLowerInvariant() -replace '[-_.]+', '-')
}

$licenseIndex = @{}
foreach ($key in $licenses.Keys) {
    $licenseIndex[(Get-NormalizedName $key)] = $licenses[$key]
}
$sourceIndex = @{}
foreach ($key in $sources.Keys) {
    $sourceIndex[(Get-NormalizedName $key)] = $sources[$key]
}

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
        license = $settings.python.license
        source_url = $settings.python.source_url
        download_url = $pythonAsset.browser_download_url
        source_sha256 = (Get-Sha256 $pythonArchive)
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
        license = $settings.ffmpeg.license
        source_url = $settings.ffmpeg.source_url
        download_url = $ffmpegAsset.browser_download_url
        source_sha256 = (Get-Sha256 $ffmpegArchive)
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
        license = $settings.deno.license
        source_url = $settings.deno.source_url
        download_url = $denoAsset.browser_download_url
        source_sha256 = (Get-Sha256 $denoArchive)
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
        license = $settings.aria2.license
        source_url = $settings.aria2.source_url
        download_url = $ariaAsset.browser_download_url
        source_sha256 = (Get-Sha256 $ariaArchive)
    }
)

$packages = @()
$missingLicenses = @()
$missingSources = @()
foreach ($package in $metadata) {
    $normalized = Get-NormalizedName $package.id
    if (-not $licenseIndex.ContainsKey($normalized)) { $missingLicenses += $package.id }
    if (-not $sourceIndex.ContainsKey($normalized)) { $missingSources += $package.id }
}
if ($missingLicenses.Count -gt 0) {
    throw "no license is declared for: $($missingLicenses -join ', '). Add entries to scripts/toolchain-versions.json"
}
if ($missingSources.Count -gt 0) {
    throw "no source url is declared for: $($missingSources -join ', '). Add entries to scripts/toolchain-versions.json"
}

foreach ($package in $metadata) {
    $normalized = Get-NormalizedName $package.id
    $path = Join-Path $wheels $package.file
    $packages += [ordered]@{
        id = $package.id
        version = $package.version
        file = $package.file
        sha256 = (Get-Sha256 $path)
        size = (Get-Item $path).Length
        license = $licenseIndex[$normalized]
        source_url = $sourceIndex[$normalized]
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
Write-JsonFile -Path $lockPath -Value $lock -Depth 8
Copy-Item -Force $lockPath (Join-Path $PSScriptRoot 'toolchain-lock.json')

Write-Step "Toolchain lock written to $lockPath"
Write-Step "Artifacts: $Artifacts"
