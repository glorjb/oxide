// Minimal Chrome DevTools Protocol driver for headless Edge (Node 24: global WebSocket + fetch).
import { spawn } from 'node:child_process';
import { writeFileSync, mkdirSync } from 'node:fs';

const EDGE = process.env.EDGE || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';

export async function launch({ port = 9333, width = 1920, height = 1080, scale = 2, profile } = {}) {
  mkdirSync(profile, { recursive: true });
  const proc = spawn(EDGE, [
    '--headless=new', `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`,
    '--no-first-run', '--no-default-browser-check', '--hide-scrollbars', '--mute-audio',
    '--force-color-profile=srgb', `--force-device-scale-factor=${scale}`, '--disable-features=Translate', `--window-size=${width},${height}`, 'about:blank',
  ], { stdio: 'ignore' });
  let targets;
  for (let i = 0; i < 200; i++) {
    try { targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json(); if (targets.some(t => t.type === 'page')) break; } catch {}
    await sleep(200);
  }
  const page = targets.find(t => t.type === 'page');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  let id = 0; const pending = new Map(); const listeners = [];
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.id && pending.has(msg.id)) { const { r, j } = pending.get(msg.id); pending.delete(msg.id); msg.error ? j(new Error(JSON.stringify(msg.error))) : r(msg.result); }
    else if (msg.method) listeners.forEach(f => f(msg));
  };
  const send = (method, params = {}) => new Promise((r, j) => { const i = ++id; pending.set(i, { r, j }); ws.send(JSON.stringify({ id: i, method, params })); });
  await send('Page.enable'); await send('Runtime.enable');
  // The real scale comes from the switch above: emulating it draws sandboxed frames at half size.
  const { windowId } = await send('Browser.getWindowForTarget');
  const inner = JSON.parse((await send('Runtime.evaluate', { expression: 'JSON.stringify([outerWidth - innerWidth, outerHeight - innerHeight])', returnByValue: true })).result.value);
  await send('Browser.setWindowBounds', { windowId, bounds: { width: width + inner[0], height: height + inner[1] } });
  const api = {
    send,
    async goto(url) {
      const loaded = new Promise(r => { const f = (m) => { if (m.method === 'Page.loadEventFired') { listeners.splice(listeners.indexOf(f), 1); r(); } }; listeners.push(f); });
      await send('Page.navigate', { url }); await loaded;
    },
    async eval(expr) {
      const r = await send('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true });
      if (r.exceptionDetails) throw new Error('eval: ' + JSON.stringify(r.exceptionDetails).slice(0, 400));
      return r.result.value;
    },
    async shot(file, { format = 'png', quality } = {}) {
      const r = await send('Page.captureScreenshot', { format, quality, captureBeyondViewport: false });
      writeFileSync(file, Buffer.from(r.data, 'base64'));
    },
    close() { try { ws.close(); } catch {} proc.kill(); },
  };
  return api;
}

export const sleep = (ms) => new Promise(r => setTimeout(r, ms));
