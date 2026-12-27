# Has the shaders of GPUI compiled, which only works on Windows, and keeps them in packaging\shaders for
# scripts/bundle.sh, which builds Quire elsewhere. Needed once GPUI has a new version with other shaders;
# scripts/bundle.sh says so.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$said = cargo build --release --locked -p gpui-pre-d3d11 --message-format json
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$said = $said | ForEach-Object { ConvertFrom-Json $_ }
$made = ($said | Where-Object { $_.reason -eq "build-script-executed" -and $_.package_id -match "gpui-pre-d3d11" }).out_dir
$crate = ($said | Where-Object { $_.reason -eq "compiler-artifact" -and $_.package_id -match "gpui-pre-d3d11" } | Select-Object -First 1).manifest_path
$source = Join-Path (Split-Path $crate) "src\shaders.hlsl"

Remove-Item packaging\shaders\*.cso
Copy-Item "$made\*.cso" packaging\shaders
$sum = (Get-FileHash $source -Algorithm SHA256).Hash.ToLower()
[IO.File]::WriteAllText((Join-Path (Get-Location) "packaging\shaders\made-from.txt"), $sum)
Write-Host "Made $((Get-ChildItem packaging\shaders\*.cso).Count) shaders in packaging\shaders"
