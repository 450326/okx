# Dot-source this file from the repository before local Windows builds/tests.
# No persistent or machine-wide changes. Keep generated files in this checkout.
$projectRoot=Split-Path -Parent $PSScriptRoot
$nativeBuild=Join-Path $projectRoot 'build\okx-native'
$null=New-Item -ItemType Directory -Force -Path "$nativeBuild\tmp"
$env:TEMP="$nativeBuild\tmp"
$env:TMP=$env:TEMP
$env:TMPDIR=$env:TEMP
$env:CARGO_HOME="$nativeBuild\cargo"
$env:CARGO_TARGET_DIR="$nativeBuild\target"
if (Test-Path -LiteralPath "$nativeBuild\rustup\toolchains") {
    $env:RUSTUP_HOME="$nativeBuild\rustup"
}
$env:OKX_NATIVE_CACHE="$nativeBuild\installer-tools"
$env:OKX_NATIVE_HOME="$nativeBuild\dev-data"
$env:GRADLE_USER_HOME="$nativeBuild\gradle"
$env:ANDROID_USER_HOME="$nativeBuild\android-user"
$env:npm_config_cache="$nativeBuild\npm-cache"
$env:PIP_CACHE_DIR="$nativeBuild\pip-cache"
$env:PYTHONPYCACHEPREFIX="$nativeBuild\pycache"
foreach($folder in @("$nativeBuild\mingw64\bin","$nativeBuild\cargo\bin")) {
    if ((Test-Path -LiteralPath $folder) -and $folder -notin ($env:Path -split ';')) {
        $env:Path="$folder;$env:Path"
    }
}
