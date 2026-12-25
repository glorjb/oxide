// The page and the engine are built separately, so check that they agree on the routes.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';

const root = new URL('../../', import.meta.url);
const read = p => readFileSync(new URL(p, root), 'utf8');
const shape = p => p.replace(/\?.*$/, '').replace(/\$\{[^}]*\}/g, '*').replace(/\{[^}]*\}/g, '*').replace(/\/$/, '');

test('every API path the page calls exists in the engine', () => {
  const lib = read('crates/oxide-daemon/src/lib.rs');
  const routes = new Set([...lib.matchAll(/\.route\(\s*"([^"]+)"/g)].map(m => shape(m[1].replace(/^\/api/, ''))));
  assert.ok(routes.size > 60, `only ${routes.size} routes found`);
  const missing = new Set();
  let calls = 0;
  for (const f of readdirSync(new URL('ui/js/', root))) {
    for (const [, path] of read(`ui/js/${f}`).matchAll(/\bapi\(\s*['`](\/[^'`]*)['`]/g)) {
      calls++;
      const want = shape(path);
      if (![...routes].some(r => r === want || new RegExp('^' + r.replace(/\*/g, '[^/]+') + '$').test(want))) missing.add(`${f}: ${path}`);
    }
  }
  assert.ok(calls > 70, `only ${calls} calls found`);
  assert.deepEqual([...missing], []);
});

test('every action used in the page has a handler', () => {
  const all = readdirSync(new URL('ui/js/', root)).map(f => read(`ui/js/${f}`)).join('\n');
  const used = [...(all + read('ui/index.html')).matchAll(/data-(?:act|change|input)="([\w.-]+)"/g)].map(m => m[1]);
  const missing = [...new Set(used)].filter(a => !new RegExp(`(^|[\\s{,])(['"]?)${a.replace(/[.\-]/g, '\\$&')}\\2\\s*[:,(}]`, 'm').test(all.replace(/data-(?:act|change|input)="[^"]*"/g, '')));
  assert.deepEqual(missing, []);
});

test('every event the page handles is one the engine sends', () => {
  const rust = read('crates/oxide-protocol/src/lib.rs');
  const at = rust.indexOf('pub enum OxideEvent');
  assert.match(rust.slice(at - 200, at), /tag = "event", rename_all = "snake_case"/, 'the page reads the name from `event`');
  assert.match(read('ui/js/main.js'), /HANDLE\[m\.event\]/);
  const sent = [...rust.slice(at, rust.indexOf('\n}\n', at)).matchAll(/^    ([A-Z]\w+)/gm)].map(m => m[1].replace(/(?!^)([A-Z])/g, '_$1').toLowerCase());
  const main = read('ui/js/main.js');
  const handled = [...main.slice(main.indexOf('const HANDLE = {'), main.indexOf('\n};', main.indexOf('const HANDLE = {'))).matchAll(/^  (\w+):/gm)].map(m => m[1]);
  assert.ok(handled.length > 10);
  assert.deepEqual(handled.filter(h => !sent.includes(h)), []);
});
