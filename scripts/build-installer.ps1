param(
  [switch]$Check,
  [switch]$Publish
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root
. (Join-Path $PSScriptRoot 'pnpm-env.ps1')
$pnpmEnv = Initialize-PnpmEnv
$env:Path = "$(Split-Path -Parent $pnpmEnv.Exe);$env:Path"
$hasToken = -not [string]::IsNullOrWhiteSpace($env:GH_TOKEN)

Write-Host "node: $($pnpmEnv.NodePath)"
Write-Host "pnpm: $($pnpmEnv.Exe)"
Write-Host "root: $root"
if ($Publish) {
  if ($hasToken) { Write-Host 'GH_TOKEN 已设置，构建通过后将发布到 GitHub Releases' }
  else { Write-Host 'GH_TOKEN 未设置，仅本地构建' }
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
  throw '请安装 Windows x64 Rust 工具链，并将 cargo 添加到 PATH。详见 README.md'
}
cargo --version
if ($Check) { return }

foreach ($project in @('frontend', 'backend', 'desktop')) {
  $dir = Join-Path $root $project
  Write-Host "准备 $project 依赖"
  if ((Invoke-Pnpm $pnpmEnv @('--dir', $dir, 'install', '--frozen-lockfile', '--ignore-scripts')) -ne 0) {
    throw "$project 依赖安装失败"
  }
}
$task = if ($Publish) { 'publish' } else { 'dist:win' }
if ((Invoke-Pnpm $pnpmEnv @('--dir', (Join-Path $root 'desktop'), 'run', $task)) -ne 0) {
  throw '桌面构建失败'
}
Write-Host '安装程序位于 desktop\release\OKX-Trading-Setup-*.exe'
