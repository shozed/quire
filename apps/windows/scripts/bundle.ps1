# Builds Quire into dist\Quire. -Dev makes a quick build, and -Install also puts it where Windows has
# apps for one person, with a shortcut in the Start menu. -For x64 or -For arm64 builds for PCs of that
# kind, whichever this one is, into dist\Quire-x64 or dist\Quire-arm64. Beside that it puts the program under
# the name that it has in a release, for scripts/release.sh.
param([switch]$Dev, [switch]$Install, [ValidateSet("x64", "arm64")][string]$For)
$ErrorActionPreference = "Stop"
if ($For -and $Install) { throw "-Install is for this PC, so it does not go with -For." }
Set-Location (Join-Path $PSScriptRoot "..")

$kind = if ($Dev) { "debug" } else { "release" }
$options = @()
if (-not $Dev) { $options += "--release" }
if ($For) {
    $triple = @{ x64 = "x86_64-pc-windows-msvc"; arm64 = "aarch64-pc-windows-msvc" }[$For]
    $options += "--target", $triple
}
cargo build @options
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
if ($For) { $target = Join-Path $target $triple }
$dist = if ($For) { "dist\Quire-$For" } else { "dist\Quire" }
New-Item -ItemType Directory -Force $dist | Out-Null
Copy-Item (Join-Path $target "$kind\quire.exe") "$dist\quire.exe" -Force
Write-Host "Made $dist\quire.exe"
if (-not $Dev) {
    $own = if ((rustc -vV) -match "^host: aarch64") { "arm64" } else { "x64" }
    $name = "dist\quire-windows-$(if ($For) { $For } else { $own }).exe"
    Copy-Item "$dist\quire.exe" $name -Force
    Write-Host "Made $name"
}

if ($Install) {
    $home_ = Join-Path $env:LOCALAPPDATA "Programs\Quire"
    New-Item -ItemType Directory -Force $home_ | Out-Null
    # A running program cannot be written over.
    try { Copy-Item "dist\Quire\quire.exe" $home_ -Force } catch { throw "Close Quire first, then try again." }
    $menu = [Environment]::GetFolderPath("Programs")
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $menu "Quire.lnk"))
    $shortcut.TargetPath = Join-Path $home_ "quire.exe"
    $shortcut.WorkingDirectory = $home_
    $shortcut.Save()
    Write-Host "Installed in $home_"
}
