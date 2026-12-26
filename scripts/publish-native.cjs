// Run locally after native-release.ps1 has signed the release index. Node 22+.
// No secrets in arguments or artifacts. Only publish new prereleases from main.
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const root = path.resolve(__dirname, '..');
const repo = '450326/okx';
const {assets,channels} = require('./native-assets.cjs');
const [action, directory, commit, bodyFile] = process.argv.slice(2);
const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim();
const sha256 = b => crypto.createHash('sha256').update(b).digest('hex');
const read = name => fs.readFileSync(path.join(directory, name));
const pin = fs.readFileSync(path.join(root, 'native/update-key.txt'), 'utf8').trim();
const key = crypto.createPublicKey({ format: 'jwk', key: {
  kty: 'OKP', crv: 'Ed25519', x: Buffer.from(pin, 'base64').toString('base64url')
}});
function unpack(envelope) {
  const { payload, signature } = JSON.parse(envelope);
  const bytes = Buffer.from(payload, 'base64');
  assert(crypto.verify(null, bytes, key, Buffer.from(signature, 'base64')), 'Bad signed index');
  return JSON.parse(bytes);
}

function localPlan() {
  assert(['verify', 'stage', 'publish', 'public'].includes(action) && directory && /^[a-f0-9]{40}$/.test(commit),
    'Usage: node scripts/publish-native.cjs verify|stage|publish|public <artifacts> <commit> [release-notes.md]');
  assert.equal(git('branch', '--show-current'), 'main');
  assert.equal(git('rev-parse', commit + '^{commit}'), commit);
  git('merge-base', '--is-ancestor', commit, 'origin/main');
  assert.equal(git('diff', '--name-only', commit, '--', 'native'), '', 'Rebuild native changes before publishing');
  const raw = read('native.json');
  const { version, files, notes } = unpack(raw);
  const plan = require('./native-version.cjs').check();
  assert(version === plan.app && notes && [...notes].length <= 220);
  const cargo = git('show', commit + ':native/Cargo.toml');
  assert.equal(cargo.match(/^version = "([^"]+)"$/m)[1], version);
  const live = unpack(fs.readFileSync(path.join(root, 'updates/agent.json')));
  assert(live.version === version ? action === 'public' : plan.apps.indexOf(live.version) < plan.apps.indexOf(version),
    'Cannot republish or downgrade');
  if (live.version==='2.0.0-alpha.8') {
    assert.equal(version, require('./native-assets.cjs').bridge, 'The first update must support legacy clients');
  }
  const expected = assets(version);
  assert.deepEqual(files.map(f=>f.name), expected.map(f=>f.name));
  for (const [index,f] of files.entries()) {
    f.source = expected[index].source || f.name;
    const bytes = read(f.source);
    assert(f.size > 0 && f.size <= 160*1024*1024 && f.size === bytes.length);
    assert.equal(sha256(bytes), f.sha256, 'Artifact mismatch: ' + f.name);
  }
  const sums = read('SHA256SUMS.txt');
  assert.equal(sums.toString(), files.map(f=>f.sha256+'  '+f.name+'\n').join(''));
  files.push({ name: 'SHA256SUMS.txt', size: sums.length, sha256: sha256(sums) });
  return { tag: 'v'+version, title: 'OKX AI Agent '+version, files, raw };
}

function client() {
  const credential = execFileSync('git', ['credential', 'fill'], {
    cwd: root, encoding: 'utf8', input: 'protocol=https\nhost=github.com\npath='+repo+'.git\n\n',
    env: { ...process.env, GIT_TERMINAL_PROMPT: '0', GCM_INTERACTIVE: 'never' }
  });
  const token = credential.match(/^password=(.+)$/m)?.[1]?.trim();
  assert(token, 'Missing GitHub authorization');
  return async (route, method='GET', body) => {
    const upload = Buffer.isBuffer(body);
    const host = upload ? 'uploads.github.com' : 'api.github.com';
    const res = await fetch('https://'+host+'/repos/'+repo+route, {
      method, redirect: 'error', signal: AbortSignal.timeout(150000),
      headers: {
        Authorization: 'Bearer '+token, 'User-Agent': 'OKX-Native-Publisher',
        Accept: 'application/vnd.github+json', 'X-GitHub-Api-Version': '2022-11-28',
        'Content-Type': upload ? 'application/octet-stream' : 'application/json'
      },
      body: upload ? body : JSON.stringify(body)
    });
    if (!res.ok) throw new Error(method+' '+route+' returned '+res.status);
    return res.json();
  };
}

function checkAsset(asset, file) {
  assert.equal(asset.name, file.name);
  assert.equal(asset.size, file.size);
  assert.equal(asset.digest, 'sha256:'+file.sha256);
  assert.equal(asset.state, 'uploaded');
}

async function main() {
  const { tag, title, files, raw } = localPlan();
  console.log('Verified signed index and all local files', tag);
  if (action === 'verify') return;
  const api = client();
  const releases = await api('/releases?per_page=100');
  let release = releases.find(r=>r.tag_name === tag);
  if (action === 'stage' && !release) {
    const body = fs.readFileSync(bodyFile,'utf8').trim();
    assert(body.length && body.length < 10000);
    assert.equal(git('ls-remote', '--tags', 'origin', 'refs/tags/'+tag), '', 'Tag already exists');
    release = await api('/releases', 'POST', {
      tag_name: tag, target_commitish: commit, name: title, body, draft: true, prerelease: true, make_latest: 'false'
    });
  }
  assert(release && release.prerelease && release.target_commitish === commit, 'Wrong target or release');
  assert.equal(release.draft, action !== 'public', 'Never overwrite a public release');
  const route='/releases/'+release.id;
  if (action === 'stage') {
    for (const f of files) {
      let asset = release.assets.find(a=>a.name===f.name);
      if (!asset) {
        const bytes = read(f.source || f.name);
        assert.equal(sha256(bytes),f.sha256);
        asset = await api(route+'/assets?name='+encodeURIComponent(f.name),'POST',bytes);
      }
      checkAsset(asset,f);
      console.log('Staged',f.name);
    }
    release=await api(route);
  }
  assert.equal(release.assets.length, files.length);
  for (const f of files) checkAsset(release.assets.find(a=>a.name===f.name), f);
  if (action === 'stage') return;
  if (action === 'publish') {
    const runs = await api('/actions/runs?event=push&head_sha='+commit);
    assert(runs.workflow_runs.some(r=>r.name==='Native mobile' && r.head_branch==='main' && r.head_sha===commit && r.conclusion==='success'), 'Wait for all native checks');
    release=await api(route, 'PATCH', {draft:false,prerelease:true,make_latest:'false'});
  }
  assert(release.prerelease && !release.draft);
  assert.equal(git('ls-remote','--tags','origin','refs/tags/'+tag).split(/\s/)[0],commit);
  console.log(release.html_url);
  // Always re-download without credentials. Do not promote a partly available release.
  for (const f of files) {
    const url='https://github.com/'+repo+'/releases/download/'+tag+'/'+f.name;
    const data=execFileSync('curl.exe',['--fail','--silent','--show-error','--location','--proto','=https','--proto-redir','=https',
      '--max-time','150','--retry','3',url],{maxBuffer:f.size+1024});
    assert.equal(data.length,f.size);
    assert.equal(sha256(data),f.sha256);
    console.log('Public SHA-256 OK',f.name);
  }
  const targets=channels(tag.slice(1)).map(name=>'updates/'+name+'.json')
    .filter(name=>!fs.readFileSync(path.join(root,name)).equals(raw));
  for (const name of targets) {
    assert.equal(git('status','--porcelain','--',name), '', 'Uncommitted update index changes');
  }
  for (const name of targets) fs.writeFileSync(path.join(root,name),raw);
  console.log('Verified public packages. Commit the signed index changes with the change log to activate.', targets);
}
main().catch(error=>{ console.error(error.message); process.exitCode=1; });
