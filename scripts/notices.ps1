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
$lines.Add('| Component | License | Source |')
$lines.Add('| --- | --- | --- |')
$lines.Add('| Python (python-build-standalone) | PSF-2.0 | https://github.com/astral-sh/python-build-standalone |')
$lines.Add('| yt-dlp | Unlicense | https://github.com/yt-dlp/yt-dlp |')
$lines.Add('| curl_cffi | MIT | https://github.com/lexiforest/curl_cffi |')
$lines.Add('| mutagen | GPL-2.0-or-later | https://github.com/quodlibet/mutagen |')
$lines.Add('| Deno | MIT | https://github.com/denoland/deno |')
$lines.Add('| aria2 | GPL-2.0-or-later | https://github.com/aria2/aria2 |')
$lines.Add('| ffmpeg | GPL-2.0-or-later | https://ffmpeg.org |')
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
