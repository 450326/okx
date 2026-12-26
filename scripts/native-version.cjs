// Display versions advance one component only. Build counters stay platform-specific.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const crypto = require('node:crypto');
const path = require('node:path');
const root = path.resolve(__dirname, '..');
const base = '2.0.0-alpha.8';
const fields = ['major','normal','small'];
function next(current, change) {
  const core = current === base ? '2.0.0' : current;
  assert(/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(core), 'Expected x.y.z');
  const numbers = core.split('.').map(Number);
  const index = fields.indexOf(change);
  assert(index >= 0, 'Choose small, normal or major');
  numbers[index]++;
  assert(numbers.every(n=>n <= 65535), 'Version exceeds Windows file version bounds');
  return numbers.join('.');
}

function plan(records) {
  assert.deepEqual(records[0], {version:base,change:'base',target:'app'});
  const apps = [base];
  let current = base, content;
  for (const {version,change,target} of records.slice(1)) {
    assert(['app','hot','both'].includes(target));
    assert.equal(version, next(current,change), 'Only the selected component may increase by one');
    if (target !== 'hot') apps.push(version);
    if (target !== 'app') content = version;
    current = version;
  }
  return {current,apps,app:apps.at(-1),content,sequence:7+records.length,android:20007+apps.length,ios:7+apps.length};
}

function repo(dir) {
  const read = name => fs.readFileSync(path.join(dir,name),'utf8');
  const json = name => JSON.parse(read(name));
  const key = crypto.createPublicKey({format:'jwk',key:{
    kty:'OKP',crv:'Ed25519',x:Buffer.from(read('native/update-key.txt').trim(),'base64').toString('base64url')
  }});
  const signed = name => {
    const {payload,signature} = json('updates/'+name+'.json');
    const bytes = Buffer.from(payload,'base64');
    assert(crypto.verify(null,bytes,key,Buffer.from(signature,'base64')), 'Invalid '+name+' signature');
    return JSON.parse(bytes);
  };
  return {read,json,signed};
}

function contentDocument(dir=root) {
  const {json}=repo(dir);
  const source=json('updates/content.json');
  const index=json('updates/versions.json').findIndex(r=>r.version===source.version);
  assert(index>0 && !('features' in source) && !('sequence' in source));
  return {...source,sequence:8+index,features:json('updates/market-views.json')};
}

function check(dir=root, checkContent=true) {
  const {read,json,signed} = repo(dir);
  const v = plan(json('updates/versions.json'));
  const cargo = read('native/Cargo.toml').match(/^version = "([^"]+)"$/m)[1];
  assert.equal(cargo,v.app,'Installer version differs from release plan');
  assert.equal(read('native/Cargo.lock').match(/name = "okx-native"\r?\nversion = "([^"]+)"/)[1],v.app);
  const apk = read('native/android/AndroidManifest.xml');
  assert(apk.includes('android:versionName="'+v.app+'"') && apk.includes('android:versionCode="'+v.android+'"'));
  const ios = read('native/ios/Info.plist');
  assert(ios.includes('CFBundleShortVersionString</key><string>'+v.app+'</string>'));
  assert(ios.includes('CFBundleVersion</key><string>'+v.ios+'</string>'));
  const legacy = signed('native').version;
  const agent = signed('agent').version;
  assert(v.apps.includes(agent) && v.apps.includes(legacy), 'Unknown active installer');
  const {bridge} = require('./native-assets.cjs');
  assert.equal(legacy, agent === base ? base : bridge, 'Keep the Alpha updater on its migration release');
  const catalog=json('updates/content.json'), filters=json('updates/market-views.json');
  assert.equal(catalog.version,v.content);
  assert.equal(catalog.filter_revision,filters.revision);
  if (checkContent) {
    assert.deepEqual(signed('catalog'),contentDocument(dir),'Sign the updated content before committing');
    assert.deepEqual(signed('features'),filters,'Sign the updated views before committing');
  }
  return v;
}

function prepare(dir, change, target) {
  assert(['app','hot'].includes(target),'Use app or hot');
  const {read,json,signed} = repo(dir);
  const before = check(dir,false);
  const version = next(before.current,change);
  const content = json('updates/content.json'), filters = json('updates/market-views.json');
  const old = signed('catalog'), views = signed('features');
  assert.equal(content.version,old.version,'Sign the pending version before preparing another');
  assert.equal(filters.revision,views.revision,'Do not edit revision numbers by hand');
  const changedViews = JSON.stringify(filters.views)!==JSON.stringify(views.views);
  const changed = changedViews || JSON.stringify(old)!==JSON.stringify(contentDocument(dir));
  assert(target!=='hot' || changed, 'Nothing to hot-update');
  const records = json('updates/versions.json');
  records.push({version,change,target:target==='app' && changed?'both':target});
  const after = plan(records);
  const edits = new Map();
  function replace(name,pattern,value) {
    const input = edits.get(name) ?? read(name);
    const output = input.replace(pattern,value);
    assert.notEqual(output,input,'Missing or unchanged version field in '+name);
    edits.set(name,output);
  }
  if (target==='app') {
    replace('native/Cargo.toml',/^version = "[^"]+"$/m,'version = "'+version+'"');
    replace('native/Cargo.lock',/(name = "okx-native"\r?\nversion = ")[^"]+"/,'$1'+version+'"');
    replace('native/android/AndroidManifest.xml',/android:versionName="[^"]+"/,'android:versionName="'+version+'"');
    replace('native/android/AndroidManifest.xml',/android:versionCode="\d+"/,'android:versionCode="'+after.android+'"');
    replace('native/ios/Info.plist',/(CFBundleShortVersionString<\/key><string>)[^<]+/,'$1'+version);
    replace('native/ios/Info.plist',/(CFBundleVersion<\/key><string>)\d+/,'$1'+after.ios);
  }
  if (changed) replace('updates/content.json',/("version":\s*")[^"]+"/,'$1'+version+'"');
  if (changedViews) {
    replace('updates/market-views.json',/("revision":\s*)\d+/,'$1'+(views.revision+1));
    replace('updates/content.json',/("filter_revision":\s*)\d+/,'$1'+(views.revision+1));
  }
  replace('updates/versions.json',/\s*\]\s*$/,',\n  { "version": "'+version+'", "change": "'+change+'", "target": "'+records.at(-1).target+'" }\n]\n');
  const original = new Map();
  try {
    for (const [name,value] of edits) {
      original.set(name,read(name));
      fs.writeFileSync(path.join(dir,name),value);
    }
    return check(dir,false);
  } catch (err) {
    for (const [name,value] of original) fs.writeFileSync(path.join(dir,name),value);
    throw err;
  }
}
if (require.main===module) {
  const [command='check',change,target]=process.argv.slice(2);
  assert(['check','next'].includes(command),'Use check or next small|normal|major hot|app');
  const result = command==='next' ? prepare(root,change,target) : check();
  console.log('OKX AI Agent',result.current,'#'+result.sequence,'app',result.app,'content',result.content);
}
module.exports={next,plan,check,prepare,contentDocument};
