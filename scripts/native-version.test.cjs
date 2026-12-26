const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const {execFileSync} = require('node:child_process');
const {next,plan,prepare,check} = require('./native-version.cjs');
const {bridge,assets,channels} = require('./native-assets.cjs');

test('advance exactly one component, including across decimal boundaries',()=>{
  assert.equal(next('2.3.4','small'),'2.3.5');
  assert.equal(next('2.3.4','normal'),'2.4.4');
  assert.equal(next('2.3.4','major'),'3.3.4');
  assert.equal(next('2.9.9','normal'),'2.10.9');
  assert.equal(next('2.9.9','small'),'2.9.10');
  assert.throws(()=>next('2.3.4','alpha'));
  assert.throws(()=>next('2.3.65535','small'));
  const records=[{version:'2.0.0-alpha.8',change:'base',target:'app'}];
  for(const version of ['2.0.0-alpha.9','2.1.1','2.0.1','2.2.0']) {
    assert.throws(()=>plan([...records,{version,change:'normal',target:'app'}]));
  }
});

test('the signed catalog and all installer versions match the local plan',()=>check());

// Exercise the exact signing tool in a disposable directory with an ephemeral test key.
function fixture(t) {
  const buildTmp=path.resolve(__dirname,'../build/okx-native/tmp');
  fs.mkdirSync(buildTmp,{recursive:true});
  const tmp=fs.realpathSync(buildTmp);
  const dir=fs.mkdtempSync(path.join(tmp,'agent-version-test-'));
  t.after(()=>{
    assert.equal(path.dirname(fs.realpathSync(dir)),tmp);
    assert(path.basename(dir).startsWith('agent-version-test-'));
    fs.rmSync(dir,{recursive:true,force:true});
  });
  const file=name=>path.join(dir,name);
  const save=(name,value)=>fs.writeFileSync(file(name),JSON.stringify(value,null,2)+'\n');
  const json=name=>JSON.parse(fs.readFileSync(file(name),'utf8'));
  for (const name of ['updates/content.json','updates/market-views.json','updates/versions.json',
    'native/Cargo.toml','native/Cargo.lock','native/android/AndroidManifest.xml','native/ios/Info.plist',
    'scripts/native-index.cjs','scripts/native-assets.cjs','scripts/native-version.cjs']) {
    fs.mkdirSync(path.dirname(file(name)),{recursive:true});
    fs.copyFileSync(path.resolve(__dirname,'..',name),file(name));
  }
  const key=crypto.generateKeyPairSync('ed25519');
  fs.writeFileSync(file('native/update-key.txt'),Buffer.from(key.publicKey.export({format:'jwk'}).x,'base64url').toString('base64'));
  const input=key.privateKey.export({type:'pkcs8',format:'der'}).toString('base64');
  const sign=(task,...args)=>execFileSync(process.execPath,[file('scripts/native-index.cjs'),task,...args],
    {cwd:dir,input,stdio:'pipe'});
  const payload=Buffer.from(JSON.stringify({version:'2.0.0-alpha.8'}));
  for (const name of ['native','agent']) save('updates/'+name+'.json',{
    payload:payload.toString('base64'),signature:crypto.sign(null,payload,key.privateKey).toString('base64')
  });
  sign('features');
  sign('catalog');
  return {dir,file,json,save,sign};
}

test('hot updates leave binaries alone, next app keeps patch, repeat builds do not bump',t=>{
  const {dir,file,json,save,sign}=fixture(t);
  const before=check(dir);
  assert.throws(()=>prepare(dir,'small','hot'),/Nothing to hot-update/);
  const filters=json('updates/market-views.json');
  filters.views=filters.views.length?[]:[{name:['A','B','C','D'],rank:'movers',limit:10}];
  save('updates/market-views.json',filters);
  const content=json('updates/content.json');
  content.copy.chart[1]='Chart tools';
  save('updates/content.json',content);
  assert.throws(()=>sign('catalog'));
  const hot=prepare(dir,'small','hot');
  assert.equal(hot.current,next(before.current,'small'));
  assert.equal(hot.app,before.app);
  assert.equal(hot.sequence,before.sequence+1);
  assert.equal(hot.ios,before.ios);
  assert.equal(hot.android,before.android);
  assert.throws(()=>check(dir));
  assert.throws(()=>prepare(dir,'small','hot'));
  sign('features');
  sign('catalog');
  assert.deepEqual(check(dir),hot);
  assert.equal(json('updates/market-views.json').revision,filters.revision+1);
  const signed=fs.readFileSync(file('updates/catalog.json'));
  sign('catalog');
  assert.deepEqual(fs.readFileSync(file('updates/catalog.json')),signed);
  const app=prepare(dir,'normal','app');
  assert.equal(app.current,next(hot.current,'normal'));
  assert.equal(app.content,hot.current);
  assert.equal(app.ios,before.ios+1);
  assert.equal(app.android,before.android+1);
  assert.deepEqual(check(dir),app);
  assert.deepEqual(check(dir),app);
  const major=prepare(dir,'major','app');
  assert.equal(major.current,next(app.current,'major'));
  assert.equal(major.content,hot.current);
  assert.deepEqual(check(dir),major);
});

test('first migration carries both names for identical bytes, subsequent releases only the new name',t=>{
  const {dir,file,json,sign}=fixture(t);
  const {app}=check(dir);
  const entries=assets(app);
  const primary=entries.filter(f=>!f.source);
  assert.equal(primary.length,6);
  for (const f of primary) {
    assert.match(f.name,/^OKX-AI-Agent-/);
    fs.writeFileSync(file(f.name),'sample-'+f.name);
  }
  sign('index',dir,'test');
  const manifest=JSON.parse(Buffer.from(json('native.json').payload,'base64'));
  assert.deepEqual(manifest.files.map(f=>f.name),entries.map(f=>f.name));
  assert.equal(assets(bridge).filter(f=>f.source).length,5);
  for (const {name,source} of entries.filter(f=>f.source)) {
    const asset=key=>manifest.files.find(f=>f.name===key);
    assert.equal(asset(name).sha256,asset(source).sha256);
    assert.equal(asset(name).size,asset(source).size);
  }
  assert.deepEqual(channels(bridge),['agent','native']);
  assert.deepEqual(channels('2.2.0'),['agent']);
  assert.equal(assets('2.2.0').length,6);
});
