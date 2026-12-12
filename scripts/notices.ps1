param()

# Generates THIRD-PARTY-NOTICES.md from the real dependency graphs.
#
# Rust dependencies are read from `cargo metadata`, NuGet packages from the
# project files through `dotnet list package`, and the managed toolchain from a
# fixed table that mirrors the manifest published by publish-toolchain.ps1.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'common.ps1')
$output = Join-Path $root 'THIRD-PARTY-NOTICES.md'

$lines = New-Object System.Collections.Generic.List[string]
$lines.Add('# Third-party notices')
$lines.Add('')
$lines.Add('Watermelon is distributed under the MIT license. The components below keep')
$lines.Add('their own licenses. Engine and media tools are separate processes and packages;')
$lines.Add('they are not linked into the Watermelon binaries.')
$lines.Add('')

$lines.Add('## Managed toolchain')
$lines.Add('')
$lines.Add('The table is generated from `scripts/toolchain-lock.json`, so it always')
$lines.Add('matches the exact set the application installs.')
$lines.Add('')
$lines.Add('| Component | Version | License | Source |')
$lines.Add('| --- | --- | --- | --- |')
$lockPath = Join-Path $root 'scripts/toolchain-lock.json'
if (-not (Test-Path $lockPath)) {
    throw "toolchain lock not found: $lockPath"
}
$lock = Get-Content -Path $lockPath -Raw | ConvertFrom-Json
foreach ($component in $lock.components) {
    $lines.Add("| $($component.id) | $($component.version) | $($component.license) | $($component.source_url) |")
}
foreach ($package in $lock.packages) {
    $lines.Add("| $($package.id) | $($package.version) | $($package.license) | $($package.source_url) |")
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

$encoding = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($output, ($lines -join "`n"), $encoding)
Write-Host "Notices written to $output"
