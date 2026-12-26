# The private signing files stay under the gitignored project build directory.
param(
    [Parameter(Mandatory)][ValidateSet('Init','Android','Index','Features','Catalog')][string]$Task,
    [string]$Artifacts,
    [string]$Notes,
    [string]$JavaHome=$env:JAVA_HOME,
    [string]$ApkSigner,
    [string]$Node='node'
)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Security
$repo=Split-Path -Parent $PSScriptRoot
. "$PSScriptRoot\native-env.ps1"
$keys=Join-Path $repo 'build\private\OKXNativePublisher'
foreach ($part in @('build','build\private','build\private\OKXNativePublisher')) {
    $location=Join-Path $repo $part
    if ((Test-Path -LiteralPath $location) -and ((Get-Item -LiteralPath $location -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Use a project-local signing directory, not a junction'
    }
}
foreach ($name in @('update-key.dpapi','android-pass.dpapi','android-release.p12')) {
    git -C $repo check-ignore -q -- "build/private/OKXNativePublisher/$name"
    if ($LASTEXITCODE) {throw 'The publisher directory must be excluded from Git'}
}
$secret=Join-Path $keys 'update-key.dpapi'
$pin=Join-Path $keys 'android-pass.dpapi'
$store=Join-Path $keys 'android-release.p12'
$public=Join-Path $repo 'native\update-key.txt'
$utf8=[Text.UTF8Encoding]::new($false)
function Save-ProtectedValue([string]$File,[string]$Value) {
    if (!$Value -or (Test-Path -LiteralPath $File)) { throw 'Missing secret or file already exists' }
    $bytes=[Security.Cryptography.ProtectedData]::Protect($utf8.GetBytes($Value),$null,'CurrentUser')
    [IO.File]::WriteAllBytes($File,$bytes)
}
function Get-ProtectedValue([string]$File) {
    return $utf8.GetString([Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($File),$null,'CurrentUser'))
}
if ($Task -eq 'Init') {
    $null=New-Item -Path $keys -ItemType Directory -Force
    if (!(Test-Path -LiteralPath $secret)) {
        if (Test-Path -LiteralPath $public) { throw 'Restore the original publisher key. Do not replace the pinned public key.' }
        $value=& $Node -e "console.log(require('node:crypto').generateKeyPairSync('ed25519').privateKey.export({type:'pkcs8',format:'der'}).toString('base64'))"
        if ($LASTEXITCODE) { throw 'Could not generate signing key' }
        Save-ProtectedValue $secret $value
        $value=$null
    }
    Get-ProtectedValue $secret | & $Node "$PSScriptRoot\native-index.cjs" init
    if ($LASTEXITCODE) { throw 'Publisher key failed validation' }
    return
}
if ($Task -in 'Features','Catalog') {
    foreach ($channel in 'features','catalog') {
        Get-ProtectedValue $secret | & $Node "$PSScriptRoot\native-index.cjs" $channel
        if ($LASTEXITCODE) {throw 'Content signing failed'}
    }
    & $Node "$PSScriptRoot\native-version.cjs" check
    if ($LASTEXITCODE) {throw 'Content version check failed'}
    return
}
if (!$Artifacts) {throw 'Specify -Artifacts'}
$dir=(Resolve-Path -LiteralPath $Artifacts).Path
if ($Task -eq 'Index') {
    if (!$Notes) {throw 'Specify -Notes'}
    Get-ProtectedValue $secret | & $Node "$PSScriptRoot\native-index.cjs" index $dir $Notes
    if ($LASTEXITCODE) {throw 'Index signing failed'}
    return
}
if (!$JavaHome -or !(Test-Path -LiteralPath $ApkSigner -PathType Leaf)) {throw 'Specify -JavaHome and -ApkSigner (apksigner.jar)'}
if (!(Test-Path -LiteralPath $secret)) {throw 'Initialize the signing key first'}
$java=Join-Path $JavaHome 'bin\java.exe'
$tool=Join-Path $JavaHome 'bin\keytool.exe'
$packages=@(Get-ChildItem -LiteralPath $dir -File -Filter 'OKX-AI-Agent-*.apk')
if ($packages.Count -ne 2) {throw 'Expected both Android ABIs'}
if (!(Test-Path -LiteralPath $pin)) {
    if (Test-Path -LiteralPath (Join-Path $repo 'updates/native.json')) {throw 'Restore the existing Android release credentials before signing'}
    if (Test-Path -LiteralPath $store) {throw 'Restore the original keystore credentials'}
    $value=& $Node -e "console.log(require('node:crypto').randomBytes(32).toString('base64'))"
    if ($LASTEXITCODE) {throw 'Could not generate keystore credentials'}
    Save-ProtectedValue $pin $value
    $value=$null
} elseif (!(Test-Path -LiteralPath $store)) {throw 'Restore the original Android release keystore'}
try {
    $env:OKX_RELEASE_PASS=Get-ProtectedValue $pin
    if (!(Test-Path -LiteralPath $store)) {
        & $tool -genkeypair -storetype PKCS12 -keystore $store -storepass:env OKX_RELEASE_PASS -alias native -keyalg RSA -keysize 3072 -validity 10000 -dname 'CN=OKX Native Community Release'
        if ($LASTEXITCODE) {throw 'Could not create Android release keystore'}
    }
    foreach ($apk in $packages) {
        $tmp=Join-Path $dir ($apk.Name+'.signed')
        & $java -jar $ApkSigner sign --ks $store --ks-pass env:OKX_RELEASE_PASS --v4-signing-enabled false --out $tmp $apk.FullName
        if ($LASTEXITCODE) {throw 'APK signing failed'}
        & $java -jar $ApkSigner verify --verbose --print-certs $tmp
        if ($LASTEXITCODE) {throw 'APK signature invalid'}
        Copy-Item -LiteralPath $tmp -Destination $apk.FullName -Force
        Remove-Item -LiteralPath $tmp
    }
} finally {
    Remove-Item Env:OKX_RELEASE_PASS -ErrorAction SilentlyContinue
}
