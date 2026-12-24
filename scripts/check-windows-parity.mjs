// Detect drift of the legacy Windows interface inventory, not feature completeness.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { resolve } from 'node:path';

const root = fileURLToPath(new URL('../', import.meta.url));
const read = file => readFileSync(resolve(root, file), 'utf8').replaceAll('\r\n', '\n');
const router = read('frontend/src/router/index.ts');
const services = read('frontend/src/api/services.ts');
const matrix = read('docs/windows-parity.md');

const pages = [...router.replace(/\/\/[^\n]*/g, '').matchAll(/name:\s*['"]([\w-]+)['"],\s*component:\s*\(\)\s*=>\s*import\(['"]\.\.\/pages\/\w+\.vue['"]\)/g)].map(m => m[1]);
const calls = [];
for (const [, group, body] of services.matchAll(/export const (\w+Api)\s*=\s*\{([\s\S]*?)^\};/gm)) {
  for (const [, method] of body.matchAll(/^  (?:async\s+)?(\w+)\s*\(/gm)) {
    calls.push(group + '.' + method);
  }
}
const pageRows = [], callRows = [];
for (const line of matrix.split('\n')) {
  const fields = line.split('|').map(field => field.trim());
  const name = fields[1]?.match(/^\x60([\w-]+)\x60$/)?.[1];
  if (!name) continue;
  if (name.endsWith('Api')) {
    for (const method of fields[2].split(/\s+/)) callRows.push(name + '.' + method);
  } else {
    if (!fields[2] || !fields[3]) throw Error('Missing assessment for ' + name);
    pageRows.push(name);
  }
}
function check(name, source, listed, baseline) {
  if (source.length < baseline) throw Error(name + ' inventory below v1.1.1 baseline');
  for (const key of new Set([...source, ...listed])) {
    if (source.filter(s => s === key).length !== 1 || listed.filter(s => s === key).length !== 1) {
      throw Error(name + ' missing, unknown or duplicated: ' + key);
    }
  }
  console.log(name + ' in migration checklist: ' + listed.length);
}
check('Windows pages', pages, pageRows, 12);
check('Windows API methods', calls, callRows, 59);
