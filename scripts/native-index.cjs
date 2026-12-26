// The signing key arrives on stdin from native-release.ps1. Never put it in an argument.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const assert = require('node:assert/strict');
const root = path.resolve(__dirname, '..');
const [task, dir, notes] = process.argv.slice(2);
const key = crypto.createPrivateKey({key: Buffer.from(fs.readFileSync(0,'ascii').trim(),'base64'), type:'pkcs8',format:'der'});
assert.equal(key.asymmetricKeyType, 'ed25519');
const pub = crypto.createPublicKey(key).export({format:'jwk'}).x;
const pinned = Buffer.from(pub, 'base64url').toString('base64');
const pin = path.join(root, 'native/update-key.txt');
if (task==='init' && !fs.existsSync(pin)) fs.writeFileSync(pin,pinned+'\n',{flag:'wx'});
assert.equal(fs.readFileSync(pin,'utf8').trim(),pinned,'Wrong publisher key');
if (task==='init') process.exit(0);
function envelope(raw) {
    const signature = crypto.sign(null,raw,key);
    assert(crypto.verify(null,raw,crypto.createPublicKey(key),signature));
    return JSON.stringify({payload:raw.toString('base64'),signature:signature.toString('base64')})+'\n';
}
if (task === 'features') {
    const src = path.join(root,'updates/market-views.json');
    const out = path.join(root,'updates/features.json');
    const doc = JSON.parse(fs.readFileSync(src,'utf8'));
    assert.equal(doc.schema,'okx.market-views.v1');
    assert(Number.isSafeInteger(doc.revision) && doc.revision > 0);
    assert(Array.isArray(doc.views) && doc.views.length <= 8);
    const raw = Buffer.from(JSON.stringify(doc));
    const next = envelope(raw);
    assert(Buffer.byteLength(next) <= 32768);
    if (fs.existsSync(out)) {
        const previous = JSON.parse(fs.readFileSync(out,'utf8'));
        const before = Buffer.from(previous.payload,'base64');
        assert(crypto.verify(null,before,crypto.createPublicKey(key),Buffer.from(previous.signature,'base64')));
        assert(before.equals(raw) || doc.revision > JSON.parse(before.toString()).revision, 'Increase the feature revision');
    }
    fs.writeFileSync(out,next);
    console.log('Signed market views revision',doc.revision);
    process.exit(0);
}
assert.equal(task,'index');
assert(notes && [...notes].length<=220 && !/\p{Cc}/u.test(notes));
const version = fs.readFileSync(path.join(root,'native/Cargo.toml'),'utf8').match(/^version = "([^"]+)"$/m)[1];
assert(/^\d+\.\d+\.\d+(-alpha\.\d+)?$/.test(version));
const suffixes=['arm64-v8a.apk','armeabi-v7a.apk','iOS-unsigned.ipa','linux-x64.tar.xz','windows-x64-setup.exe','windows-x64.zip'];
const files=suffixes.map(suffix=>{
    const name='OKX-Native-'+version+'-'+suffix;
    const data=fs.readFileSync(path.join(dir,name));
    assert(data.length>0 && data.length<=160*1024*1024);
    return {name,size:data.length,sha256:crypto.createHash('sha256').update(data).digest('hex')};
});
const raw=Buffer.from(JSON.stringify({version,notes,files}));
fs.writeFileSync(path.join(dir,'SHA256SUMS.txt'),files.map(f=>f.sha256+'  '+f.name+'\n').join(''));
fs.writeFileSync(path.join(dir,'native.json'),envelope(raw));
console.log('Signed',version,files.length,'files. Confirm public downloads before copying native.json to updates/.');
