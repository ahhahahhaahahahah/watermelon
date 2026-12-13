param()

# Generates THIRD-PARTY-NOTICES.md from the real dependency graphs.
#
# Rust dependencies are read from `cargo metadata`, NuGet packages from the
# project files through `dotnet list package`, and the managed toolchain from
# the resolution policy. Tool versions are resolved at install time, so the
# toolchain table lists the upstream channels instead of pinned versions.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'common.ps1')
$output = Join-Path $root 'THIRD-PARTY-NOTICES.md'

function Get-NormalizedName([string]$Name) {
    # PEP 503 normalization: comparisons must not depend on `-`, `_` or `.`.
    return ($Name.ToLowerInvariant() -replace '[-_.]+', '-')
}

$lines = New-Object System.Collections.Generic.List[string]
$lines.Add('# Third-party notices')
$lines.Add('')
$lines.Add('Watermelon is distributed under the MIT license. The components below keep')
$lines.Add('their own licenses. Engine and media tools are separate processes and packages;')
$lines.Add('they are not linked into the Watermelon binaries.')
$lines.Add('')

$lines.Add('## Managed toolchain')
$lines.Add('')
$lines.Add('The application resolves the newest release of every tool from its official')
$lines.Add('channel at install time. The table lists the channels, not pinned versions.')
$lines.Add('')
$lines.Add('| Component | Source | License |')
$lines.Add('| --- | --- | --- |')
$policyPath = Join-Path $root 'core/crates/watermelon-toolchain/policy.json'
if (-not (Test-Path $policyPath)) {
    throw "toolchain policy not found: $policyPath"
}
$policy = Get-Content -Path $policyPath -Raw | ConvertFrom-Json
foreach ($key in @('python', 'ffmpeg', 'deno', 'aria2')) {
    $entry = $policy.$key
    $lines.Add("| $($entry.id) | $($entry.source_url) | $($entry.license) |")
}
$lines.Add('')
$lines.Add('Python packages are resolved from PyPI to the newest stable release:')
$lines.Add('')
$lines.Add('| Package | Source | License |')
$lines.Add('| --- | --- | --- |')
$licenses = @{}
foreach ($property in $policy.license_overrides.PSObject.Properties) {
    $licenses[(Get-NormalizedName $property.Name)] = $property.Value
}
$sources = @{}
foreach ($property in $policy.source_overrides.PSObject.Properties) {
    $sources[(Get-NormalizedName $property.Name)] = $property.Value
}
# The top-level requirements and every package with a declared override are
# listed: a transitive dependency that pip resolves is still installed and must
# appear in the notices.
$packages = New-Object System.Collections.Generic.List[string]
$seen = @{}
foreach ($name in $policy.requirements) {
    $normalized = Get-NormalizedName $name
    if (-not $seen.ContainsKey($normalized)) {
        $seen[$normalized] = $true
        $packages.Add($name)
    }
}
foreach ($property in $policy.license_overrides.PSObject.Properties) {
    $normalized = Get-NormalizedName $property.Name
    if (-not $seen.ContainsKey($normalized)) {
        $seen[$normalized] = $true
        $packages.Add($property.Name)
    }
}
foreach ($name in $packages) {
    $normalized = Get-NormalizedName $name
    $license = if ($licenses.ContainsKey($normalized)) { $licenses[$normalized] } else { 'see repository' }
    $source = if ($sources.ContainsKey($normalized)) { $sources[$normalized] } else { 'https://pypi.org' }
    $lines.Add("| $name | $source | $license |")
}
$lines.Add('')

$lines.Add('## Rust crates')
$lines.Add('')
$lines.Add('| Crate | Version | License |')
$lines.Add('| --- | --- | --- |')
Push-Location $root
try {
    $metadataResult = Invoke-NativeOutput -FilePath 'cargo' -Arguments @('metadata', '--format-version', '1', '--all-features')
    if ($metadataResult.ExitCode -ne 0) { throw 'cargo metadata failed' }
    $metadata = ConvertFrom-Json -InputObject ($metadataResult.Output -join "`n")
    foreach ($package in ($metadata.packages | Sort-Object name -Unique)) {
        $license = if ($package.license) { $package.license } else { 'see repository' }
        $lines.Add("| $($package.name) | $($package.version) | $license |")
    }
} finally {
    Pop-Location
}
$lines.Add('')

$lines.Add('## NuGet packages')
$lines.Add('')
$lines.Add('| Package | Version |')
$lines.Add('| --- | --- |')
$projects = Get-ChildItem -Path (Join-Path $root 'desktop/src') -Filter '*.csproj' -Recurse
foreach ($project in $projects) {
    $jsonResult = Invoke-NativeOutput -FilePath 'dotnet' -Arguments @('list', $project.FullName, 'package', '--include-transitive', '--format', 'json')
    if ($jsonResult.ExitCode -ne 0) { throw "dotnet list failed for $($project.Name)" }
    $json = ConvertFrom-Json -InputObject ($jsonResult.Output -join "`n")
    foreach ($framework in $json.projects[0].frameworks) {
        foreach ($package in $framework.topLevelPackages) {
            $lines.Add("| $($package.id) | $($package.resolvedVersion) |")
        }
        if ($framework.transitivePackages) {
            foreach ($package in $framework.transitivePackages) {
                $lines.Add("| $($package.id) | $($package.resolvedVersion) |")
            }
        }
    }
}
$lines.Add('')

$lines.Add('## Fonts')
$lines.Add('')
$lines.Add('Inter is licensed under the SIL Open Font License 1.1.')
$lines.Add('JetBrains Mono is licensed under the SIL Open Font License 1.1.')
$lines.Add('')
$lines.Add('## Artwork')
$lines.Add('')
$lines.Add('The application icon is the watermelon emoji from Noto Emoji (Google),')
$lines.Add('licensed under the Apache License 2.0.')
$lines.Add('')

$encoding = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($output, ($lines -join "`n"), $encoding)
Write-Host "Notices written to $output"
