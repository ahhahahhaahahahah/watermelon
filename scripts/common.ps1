# Shared helpers for the build and publishing scripts.
#
# Every entry point dot-sources this file: the scripts are invoked independently,
# so a shared declaration is the only way to keep hashing, GitHub CLI discovery
# and JSON writing consistent across them. The file declares functions only and
# has no side effects.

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

function Find-GitHubCli {
    # The CLI is not guaranteed to be on PATH: the installer updates the user
    # environment, but an already running shell keeps its original PATH.
    $command = Get-Command gh.exe -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    foreach ($candidate in @(
        (Join-Path $env:ProgramFiles 'GitHub CLI\gh.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\GitHub CLI\gh.exe')
    )) {
        if (Test-Path $candidate) { return $candidate }
    }
    return $null
}

function Resolve-GitHubCli {
    $path = Find-GitHubCli
    if (-not $path) { throw 'GitHub CLI is not installed; install gh and authenticate it' }
    return $path
}

function Invoke-GitHubCommand {
    # Native stderr becomes a terminating error under `$ErrorActionPreference =
    # 'Stop'`, so probes that are allowed to fail run with the preference
    # relaxed. The caller reads the exit code instead of catching an exception.
    #
    # A probe discards stderr because a missing release is an expected answer.
    # A mutating command passes `-IncludeError` so its diagnostic reaches the
    # caller instead of an empty failure message.
    param([string]$Gh, [string[]]$CommandArguments, [switch]$IncludeError)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'SilentlyContinue'
    try {
        $output = if ($IncludeError) {
            & $Gh @CommandArguments 2>&1
        } else {
            & $Gh @CommandArguments 2>$null
        }
        return @{ ExitCode = $LASTEXITCODE; Output = $output }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Get-GitHubRepositorySlug([string]$Gh) {
    $result = Invoke-GitHubCommand -Gh $Gh -CommandArguments @('repo', 'view', '--json', 'nameWithOwner', '-q', '.nameWithOwner')
    if ($result.ExitCode -ne 0) { return $null }
    $slug = ($result.Output | Out-String).Trim()
    if ([string]::IsNullOrWhiteSpace($slug)) { return $null }
    return $slug
}

function Test-GitHubRelease([string]$Gh, [string]$Tag) {
    $result = Invoke-GitHubCommand -Gh $Gh -CommandArguments @('release', 'view', $Tag, '--json', 'tagName')
    return $result.ExitCode -eq 0
}

function Invoke-Native {
    # Native tools write progress to stderr, and `$ErrorActionPreference =
    # 'Stop'` turns that into a terminating error even when the tool succeeds.
    # The preference is relaxed for the call and the exit code is returned.
    param([string]$FilePath, [string[]]$Arguments)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        # `Out-Host` keeps the tool output visible without returning it from the
        # function: a pipeline would merge the output into the result and turn
        # the exit code into an array, making every comparison against zero true.
        & $FilePath @Arguments | Out-Host
        return $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Invoke-NativeOutput {
    # Captures stdout while discarding diagnostic stderr, for tools that emit
    # JSON on stdout and warnings on stderr.
    param([string]$FilePath, [string[]]$Arguments)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $output = & $FilePath @Arguments 2>$null
        return @{ ExitCode = $LASTEXITCODE; Output = $output }
    } finally {
        $ErrorActionPreference = $previous
    }
}

function Get-GitHubReleaseAssets([string]$Gh, [string]$Tag) {
    # Returns a name to digest map, or `$null` when the release does not exist.
    $result = Invoke-GitHubCommand -Gh $Gh -CommandArguments @('release', 'view', $Tag, '--json', 'assets')
    if ($result.ExitCode -ne 0) {
        return $null
    }
    $parsed = ConvertFrom-Json -InputObject ($result.Output -join "`n")
    $map = @{}
    foreach ($asset in $parsed.assets) {
        $map[$asset.name] = $asset.digest
    }
    return $map
}

function Write-JsonFile([string]$Path, $Value, [int]$Depth = 10) {
    # PowerShell 5.1 writes a UTF-8 byte order mark with `Set-Content -Encoding
    # utf8`, and JSON parsers do not skip the mark. The document is therefore
    # written as plain UTF-8 through the framework encoder.
    $json = ConvertTo-Json -InputObject $Value -Depth $Depth
    $encoding = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $json, $encoding)
}
