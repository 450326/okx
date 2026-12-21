// Build a single, ABI-independent Android APK with the official SDK command-line tools.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { execFileSync } = require('node:child_process');

const root = path.resolve(__dirname, '..');
const app = path.join(root, 'mobile/android-app');
const web = path.join(root, 'frontend/dist-android');
const output = path.join(app, 'output');
const env = process.env;
const win = process.platform === 'win32';
const sdk = env.ANDROID_SDK_ROOT || env.ANDROID_HOME || '';
const tools = env.ANDROID_BUILD_TOOLS || path.join(sdk, 'build-tools/37.0.0');
const platform = env.ANDROID_JAR || ['android-37.0', 'android-37', 'android-37.2', 'android-37.1']
  .map(name => path.join(sdk, 'platforms', name, 'android.jar')).find(p => fs.existsSync(p));
const exe = name => win ? name + '.exe' : name;
const java = name => env.JAVA_HOME ? path.join(env.JAVA_HOME, 'bin', exe(name)) : exe(name);
const tool = name => path.join(tools, exe(name));
const manifest = path.join(app, 'AndroidManifest.xml');
const xml = fs.readFileSync(manifest, 'utf8');
const minSdk = xml.match(/android:minSdkVersion="(\d+)"/)[1];
const version = xml.match(/android:versionName="([\d.]+)"/)[1];
const apkName = 'OKX-Trading-' + version + '-Android-universal.apk';
const run = (program, args, opts = {}) => execFileSync(program, args,
  { windowsHide: true, stdio: 'inherit', ...opts });
if (!platform || !fs.existsSync(tool('aapt2'))) throw Error('Install Android 37 SDK and build-tools 37.0.0');
if (!fs.existsSync(path.join(web, 'index.html'))) throw Error('Build the Android web assets first');

function signingKey() {
  if (env.OKX_ANDROID_KEYSTORE || env.OKX_ANDROID_STORE_PASS) {
    if (!env.OKX_ANDROID_KEYSTORE || !env.OKX_ANDROID_STORE_PASS) {
      throw Error('Set both OKX_ANDROID_KEYSTORE and OKX_ANDROID_STORE_PASS');
    }
    return { store: path.resolve(env.OKX_ANDROID_KEYSTORE), password: env.OKX_ANDROID_STORE_PASS };
  }
  if (!win) throw Error('Set OKX_ANDROID_KEYSTORE and OKX_ANDROID_STORE_PASS for APK signing');
  // DPAPI protects the generated password for this Windows user, outside the repository.
  const folder = path.join(os.homedir(), '.android', 'okx-trading');
  const store = path.join(folder, 'release.p12');
  const secret = path.join(folder, 'release.dpapi');
  fs.mkdirSync(folder, { recursive: true });
  const psEnv = { ...env };
  // Windows PowerShell 5 must load its own Security module even when launched by pwsh 7.
  delete psEnv.PSModulePath;
  const protect = (script, input) => run('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
    "$ErrorActionPreference='Stop';" + script],
    { input, env: psEnv, encoding: 'utf8', stdio: ['pipe', 'pipe', 'inherit'] }).trim();
  if (fs.existsSync(store) !== fs.existsSync(secret)) {
    throw Error('Incomplete signing key. Restore both files in ' + folder);
  }
  if (fs.existsSync(store)) {
    const password = protect('$s=ConvertTo-SecureString ([Console]::In.ReadToEnd());' +
      '[Console]::Write([Net.NetworkCredential]::new("",$s).Password)', fs.readFileSync(secret, 'utf8'));
    return { store, password };
  }
  const password = crypto.randomBytes(32).toString('hex');
  const encrypted = protect('ConvertFrom-SecureString (ConvertTo-SecureString ' +
    '([Console]::In.ReadToEnd()) -AsPlainText -Force)', password);
  if (!encrypted) throw Error('DPAPI protection failed');
  fs.writeFileSync(secret, encrypted, {flag:'wx'});
  run(java('keytool'), ['-genkeypair', '-storetype', 'PKCS12', '-keystore', store,
    '-storepass:env', 'OKX_ANDROID_STORE_PASS', '-alias', 'okx', '-keyalg', 'RSA', '-keysize', '3072',
    '-validity', '10000', '-dname', 'CN=OKX Trading local build'], {
    env: { ...env, OKX_ANDROID_STORE_PASS: password },
  });
  return { store, password };
}

const work = fs.mkdtempSync(path.join(os.tmpdir(), 'okx-android-build-'));
const tmp = file => path.join(work, file);
try {
  fs.mkdirSync(tmp('assets/assets'), { recursive: true });
  fs.copyFileSync(path.join(web, 'index.html'), tmp('assets/index.html'));
  for (const file of fs.readdirSync(path.join(web, 'assets'), { withFileTypes: true })) {
    if (!file.isFile() || !/^[\w.-]+\.(js|css)$/.test(file.name)) throw Error('Unexpected asset: ' + file.name);
    fs.copyFileSync(path.join(web, 'assets', file.name), tmp('assets/assets/' + file.name));
  }
  run(tool('aapt2'), ['compile', '--dir', 'res', '-o', tmp('res.zip')], { cwd: app });
  run(tool('aapt2'), ['link', '-I', platform, '--manifest', 'AndroidManifest.xml', '--java', tmp('gen'),
    '-o', tmp('base.apk'), tmp('res.zip')], { cwd: app });
  run(java('javac'), ['-source', '8', '-target', '8', '-Xlint:-options', '-encoding', 'UTF-8',
    '-bootclasspath', [platform, path.join(tools, 'core-lambda-stubs.jar')].join(path.delimiter),
    '-d', tmp('classes'), tmp('gen/com/okx/trading/R.java'), path.join(app, 'src/MainActivity.java')]);
  run(java('jar'), ['cf', tmp('classes.jar'), '-C', tmp('classes'), '.']);
  run(java('java'), ['-cp', path.join(tools, 'lib/d8.jar'), 'com.android.tools.r8.D8', '--release',
    '--min-api', minSdk, '--lib', platform, '--output', work, tmp('classes.jar')]);
  // jar normalizes ZIP entry separators on Windows. Android's AssetManager requires forward slashes.
  run(java('jar'), ['uf', tmp('base.apk'), '-C', work, 'classes.dex', '-C', work, 'assets']);
  const entries = new Set(run(java('jar'), ['tf', tmp('base.apk')], {
    encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'],
  }).split(/\r?\n/));
  for (const name of ['assets/index.html', ...fs.readdirSync(tmp('assets/assets')).map(file => 'assets/assets/' + file)]) {
    if (!entries.has(name)) throw Error('Missing APK entry: ' + name);
  }
  run(tool('zipalign'), ['-f', '4', tmp('base.apk'), tmp('aligned.apk')]);
  const { store, password } = signingKey();
  const signer = ['-jar', path.join(tools, 'lib/apksigner.jar')];
  run(java('java'), [...signer, 'sign', '--ks', store, '--ks-key-alias', env.OKX_ANDROID_ALIAS || 'okx',
    '--ks-pass', 'env:OKX_ANDROID_STORE_PASS', '--v1-signing-enabled', 'true',
    '--v2-signing-enabled', 'true', '--v3-signing-enabled', 'true', '--v4-signing-enabled', 'false',
    '--out', tmp(apkName), tmp('aligned.apk')], { env: { ...env, OKX_ANDROID_STORE_PASS: password } });
  run(tool('zipalign'), ['-c', '4', tmp(apkName)]);
  run(java('java'), [...signer, 'verify', '--verbose', '--print-certs', tmp(apkName)]);
  const data = fs.readFileSync(tmp(apkName));
  const digest = crypto.createHash('sha256').update(data).digest('hex');
  fs.mkdirSync(output, {recursive:true});
  const dest = path.join(output, apkName);
  fs.copyFileSync(tmp(apkName), dest);
  fs.writeFileSync(dest + '.sha256', digest + '  ' + apkName + '\n');
  console.log(dest, data.length, 'bytes', digest);
} finally {
  if (fs.realpathSync(path.dirname(work)) === fs.realpathSync(os.tmpdir()) &&
      path.basename(work).startsWith('okx-android-build-') && !fs.lstatSync(work).isSymbolicLink()) {
    fs.rmSync(work, {recursive:true, force:true, maxRetries:4});
  }
}
