param([switch]$Check)
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'build-installer.ps1') -Publish -Check:$Check
