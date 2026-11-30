# Build Hearth's Windows downloads (plan/windows.md, phase 5):
#   dist\hearth-<version>-windows-x86_64.zip and .msi
#
#   pwsh contrib\windows\build.ps1 -Version 0.9.0 -Assets <folder with web, themes, plugins>
#
# The programs come from target\release (cargo build --release). -Assets is a folder holding
# web\, themes\ and plugins\ with the plugins' WASM backends built (the release workflow takes
# them from the Linux archive; WASM is the same everywhere). Without -Assets the repository's
# folders are used (plugins without built backends). Needs WiX 5 for the MSI:
#   dotnet tool install --global wix --version 5.0.2
#   wix extension add -g WixToolset.Firewall.wixext/5.0.2 WixToolset.Util.wixext/5.0.2
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$Assets = "",
    [string]$Out = "dist",
    [switch]$NoMsi
)
$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $root
if (-not $Assets) { $Assets = $root }
$name = "hearth-$Version-windows-x86_64"
$stage = Join-Path $root "target\windows-dist\$name"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage, $Out | Out-Null

Copy-Item target\release\hearth.exe, target\release\hearth-bridge.exe $stage
foreach ($d in "web", "themes", "plugins") { Copy-Item -Recurse (Join-Path $Assets $d) (Join-Path $stage $d) }
# plugin sources and build folders aren't needed at run time
Get-ChildItem -Path (Join-Path $stage "plugins") -Recurse -Directory -Include "src", "target" | Remove-Item -Recurse -Force
Copy-Item hearth.example.toml $stage
Copy-Item LICENSE (Join-Path $stage "LICENSE.txt")
(Get-Content contrib\windows\README.txt -Raw).Replace("@VERSION@", $Version) | Set-Content -NoNewline (Join-Path $stage "README.txt")

$zip = Join-Path $Out "$name.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $stage -DestinationPath $zip
Write-Host "built $zip"

if (-not $NoMsi) {
    # MSI versions are numbers only: 0.9.0-rc.1 → 0.9.0
    $msiVersion = ($Version -split "[-+]")[0]
    $msi = Join-Path $Out "$name.msi"
    $log = & wix build contrib\windows\hearth.wxs -arch x64 `
        -ext WixToolset.Firewall.wixext -ext WixToolset.Util.wixext `
        -d "Version=$Version" -d "MsiVersion=$msiVersion" -d "Stage=$stage" -o $msi 2>&1
    $log | Write-Host
    if ($LASTEXITCODE -ne 0) {
        # on GitHub Actions the errors also as annotations
        if ($env:GITHUB_ACTIONS) { $log | Where-Object { "$_" -match "error" } | Select-Object -First 10 | ForEach-Object { Write-Host "::error title=wix::$_" } }
        throw "wix failed"
    }
    Write-Host "built $msi"
}
