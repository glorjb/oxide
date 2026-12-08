// Tiny client for the demo daemon (C:/oxide-demo/home, port 4098).
import { readFileSync } from 'node:fs';
export const BASE = 'http://127.0.0.1:4098';
const token = () => readFileSync('C:/oxide-demo/home/daemon.token', 'utf8').trim();
export async function call(method, path, body) {
  const r = await fetch(BASE + '/api' + path, {
    method, headers: { Authorization: 'Bearer ' + token(), 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await r.text();
  if (!r.ok) throw new Error(`${method} ${path} -> ${r.status} ${text.slice(0, 300)}`);
  return text ? JSON.parse(text) : null;
}
export const REPO = 'C:/oxide-demo/weather-app';
export async function newChat(name, driver, autonomy = 'full_auto') {
  return call('POST', '/sessions', { name, repo_path: REPO, driver, model: null, autonomy, isolate_worktree: false });
}
/** Sends a prompt; resolves when the turn ends. `onGate(gate)` may approve (return true) or hold. */
export async function turn(sid, text, { onGate } = {}) {
  let done = false, result;
  const p = call('POST', `/sessions/${sid}/prompt`, { text, attachments: [] }).then(r => { result = r; done = true; }, e => { result = e; done = true; });
  const seen = new Set();
  while (!done) {
    await new Promise(r => setTimeout(r, 1500));
    const s = await call('GET', `/sessions/${sid}`);
    for (const e of s.timeline || []) {
      if (e.type === 'gate' && !e.request.resolved && !seen.has(e.request.gate_id)) {
        seen.add(e.request.gate_id);
        if (onGate) await onGate(e.request);
        else await call('POST', `/gates/${e.request.gate_id}/resolve`, { decision: 'approve_once' });
      }
    }
  }
  await p;
  return result;
}
