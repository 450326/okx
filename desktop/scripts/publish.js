// Only the explicit publish command runs this file.
const fs = require('node:fs');
const path = require('node:path');
const { version } = require('../package.json');
const api = 'https://api.github.com/repos/450326/okx/releases';
async function request(url, method, body, type = 'application/json') {
  const response = await fetch(url, {
    method, redirect: 'error',
    headers: { Authorization: 'Bearer ' + process.env.GH_TOKEN, 'Content-Type': type },
    body,
  });
  if (!response.ok) throw new Error('GitHub release failed: HTTP ' + response.status);
  return response.json();
}
async function publish() {
  if (!process.env.GH_TOKEN) return console.log('GH_TOKEN 未设置，仅本地构建。');
  const tag = 'v' + version;
  const file = path.join(__dirname, '../release/OKX-Trading-Setup-' + version + '.exe');
  const draft = await request(api, 'POST', JSON.stringify({ tag_name: tag, name: tag, draft: true }));
  for (const asset of [file, file + '.sha256']) {
    const url = 'https://uploads.github.com/repos/450326/okx/releases/' + draft.id +
      '/assets?name=' + encodeURIComponent(path.basename(asset));
    await request(url, 'POST', fs.readFileSync(asset), 'application/octet-stream');
  }
  const result = await request(api + '/' + draft.id, 'PATCH', JSON.stringify({ draft: false }));
  console.log(result.html_url);
}
publish().catch(error => { console.error(error.message); process.exitCode = 1; });
