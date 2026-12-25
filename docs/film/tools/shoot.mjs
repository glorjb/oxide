// Films the real interface: puts it into one state after another and saves each as a frame.
// Needs demo.mjs running. Writes <film dir>/shots/*.jpg and shots.json (frames, times, pointer).
// node shoot.mjs [clip ...]
import { launch, sleep } from './cdp.mjs';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const WORK = process.env.FILM_DIR || resolve(dirname(fileURLToPath(import.meta.url)), '../../../target/film');
const OUT = join(WORK, 'shots'), LIST = join(WORK, 'shots.json');
mkdirSync(OUT, { recursive: true });
const clips = existsSync(LIST) ? JSON.parse(readFileSync(LIST, 'utf8')) : {};
const b = await launch({ port: 9334, width: 1280, height: 720, scale: 2, profile: join(WORK, 'edge') });
const page = js => b.eval(`window.F ||= {}, (async () => { ${js} })()`);

let clip, t, n;
const start = name => { clip = clips[name] = { frames: [], pointer: [] }; t = 0; n = 0; clip.name = name; };
const settle = () => page('F.quotas(); F.redraw("sidebar"); await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));');
/** Saves the current screen and shows it for `hold` seconds. */
async function snap(hold) {
  await settle();
  const file = `${clip.name}-${String(n++).padStart(3, '0')}.jpg`;
  await b.shot(join(OUT, file), { format: 'jpeg', quality: 93 });
  clip.frames.push([+t.toFixed(3), file]); t += hold; clip.length = +t.toFixed(3);
}
/** The pointer reaches the middle of `sel` at the current time; `click` draws the press. */
async function point(sel, click = false, dx = 0) {
  const r = await page(`const e = document.querySelector(${JSON.stringify(sel)}); if (!e) return null; const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2];`);
  if (!r) throw new Error('no element ' + sel);
  clip.pointer.push([+t.toFixed(3), Math.round(r[0] + dx), Math.round(r[1]), click ? 1 : 0]);
}

async function open() {
  await b.goto('http://localhost:4397/');
  await sleep(1200);
  await page(`
    const [ui, st, api, main] = await Promise.all([import('/js/ui.js'), import('/js/state.js'), import('/js/api.js'), import('/js/main.js')]);
    const look = await import('/js/look.js');
    const S = st.S, soon = h => new Date(Date.now() + h * 3600e3).toISOString();
    const quota = (driver, provider, pct, label, h) => ({ driver, provider, connected: true, five_hour_percent_remaining: pct, five_hour_resets_at: soon(h), usd_spent_today: 0, windows: [{ label, window_minutes: 300, percent_remaining: pct, resets_at: soon(h), source: 'live' }] });
    Object.assign(F, { ui, st, S, api: api.api, look, run: ui.run, HANDLE: main.HANDLE, redraw: st.redraw,
      quotas() { S.quotas = [quota('claude_cli', 'Claude', 72, '5h', 3.2), quota('codex_cli', 'Codex', 91, '5h', 4.4), quota('gemini_cli', 'Gemini', null, 'daily', 9), { driver: 'local_server', provider: 'Local', connected: true, usd_spent_today: 0, windows: [] }]; S.signIn = { claude_cli: true, codex_cli: true, gemini_cli: true }; },
      type(sel, text) { const e = document.querySelector(sel); e.value = text; e.dispatchEvent(new Event('input', { bubbles: true })); },
      chat: name => S.chats.find(c => c.name === name) });
    document.body.classList.add('in-app');
    const css = document.createElement('style'); css.textContent = '*, ::before, ::after { transition: none !important; } #prompt { caret-color: transparent; } ::-webkit-scrollbar { display: none; } .imported { display: none; }'; document.head.append(css);
    F.quotas();
    st.setPref({ folder: ${JSON.stringify(join(WORK, 'code', 'skycast').replaceAll('\\', '/'))}, theme: 'temper', scheme: {}, agent: 'claude_cli', isolate: false, panel: false, panelW: 420, sidebar: true, sidebarW: 232, chime: false, notify: false, groupBy: 'date', uiSize: 'normal', backdrop: 'none' });
    document.body.style.setProperty('--side-w', '232px');
    look.applyLook(); st.newDraft(); st.redraw();`);
  await sleep(500);
}
const importAll = () => page(`const found = await F.api('/import/scan'); await F.api('/import', { body: { items: found.map(c => ({ app: c.app, external_id: c.external_id })), all: false } }); F.S.chats = await F.api('/sessions'); F.redraw();`);
/** Opens the forecast chat with only its first `k` entries. */
const upTo = (k, busy, extra = '') => page(`
  const c = F.S.chats.find(c => c.id === F.id); c.timeline = F.full.slice(0, ${k}); c.status = ${busy ? "'running'" : "'ready_to_review'"}; c.timeline_lazy = false; F.S.startedAt[c.id] = Date.now() - 4000; ${extra} F.redraw();
  const s = document.querySelector('#scroller'); s.scrollTop = s.scrollHeight; document.querySelector('#jump').hidden = true;`);
const load = () => page(`const c = F.chat('Five-day forecast'); F.id = c.id; await F.run('chat.open', { id: c.id }); F.full = F.st.active().timeline.slice(); return F.full.length;`);

const ASK = "Add a five-day forecast under today's weather";
const CLIPS = {
  // A new chat: type the request and send it.
  async ask() {
    await page(`const c = F.chat('Five-day forecast'); F.S.chats = F.S.chats.filter(x => x !== c); await F.run('chat.new'); F.redraw();`);
    await point('#prompt', false, 60); await snap(0.5);
    for (let i = 2; i < ASK.length; i += 2) { await page(`F.type('#prompt', ${JSON.stringify(ASK.slice(0, i))})`); await snap(0.062); }
    await page(`F.type('#prompt', ${JSON.stringify(ASK)})`); await snap(0.55);
    await point('#send', true); await snap(0.3);
    await page(`F.type('#prompt', ''); F.S.chats = await F.api('/sessions'); const c = F.chat('Five-day forecast'); F.id = c.id; await F.run('chat.open', { id: c.id }); F.full = F.st.active().timeline.slice();`);
    await upTo(1, true); await snap(0.6);
  },
  // The agent works: steps, then the answer, then the page in the preview.
  async work() {
    const total = await load();
    await upTo(1, true); await snap(0.35);
    for (let k = 2; k < total; k++) { await upTo(k, true); await snap(0.3); }
    const text = await page('return F.full.at(-1).text');
    for (let i = 24; i < text.length; i += 26) { await upTo(total - 1, true, `F.S.stream[c.id] = F.full.at(-1).text.slice(0, ${i});`); await snap(0.075); }
    await upTo(total, false, 'delete F.S.stream[c.id];'); await snap(0.35);
    await page(`await F.run('preview.open', { path: F.st.prefs.folder + '/index.html' });`); await sleep(900);
    await upTo(total, false); await snap(4);
  },
  // An approval: a command waits until it is allowed.
  async gate() {
    const total = await load();
    await page(`const p = await import('/js/panel.js'); p.hidePanel();`);
    await page(`const at = new Date().toISOString(); F.full.push({ type: 'user_prompt', id: 'u2', turn: 2, text: 'Run the tests', attachments: [], created_at: at });
      F.gate = { type: 'gate', request: { gate_id: 'g1', session_id: F.id, kind: 'shell_command', summary: 'npm test', detail: 'npm test', created_at: at, resolved: null } }; F.full.push(F.gate);
      F.full.push({ type: 'tool_call', id: 't9', tool_name: 'Bash', detail: 'npm test', output: 'tests 4\\npass 4\\nfail 0', duration_ms: 1240, ok: true, created_at: at });
      F.full.push({ type: 'assistant_message', id: 'a9', turn: 2, text: 'All four tests pass, including the two new ones for the forecast.', checkpoint_id: null, model: 'claude-opus-5-6', driver: 'claude_cli', created_at: at });`);
    await upTo(total + 1, true); await point('#prompt', false); await snap(0.5);
    await upTo(total + 2, false, "c.status = 'needs_approval';"); await snap(1.5);
    await point('.gate .btn.primary', false); await snap(0.35);
    await point('.gate .btn.primary', true); await snap(0.2);
    await page(`F.gate.request.resolved = 'approve_once'`);
    await upTo(total + 2, true); await snap(0.5);
    await upTo(total + 3, true); await snap(0.35);
    await upTo(total + 4, false); await snap(3);
  },
  // The agent menu, then two agents answering the same question.
  async agents() {
    const total = await load();
    await page(`const p = await import('/js/panel.js'); p.hidePanel();`);
    await upTo(total, false); await point('[data-act="agent.menu"]', false); await snap(0.3);
    await point('[data-act="agent.menu"]', true);
    await page(`document.querySelector('[data-act="agent.menu"]').click();`); await snap(1.6);
    await page(`document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); document.querySelector('.menu')?.remove();
      const real = window.fetch; window.fetch = (u, o) => String(u).includes('/race') ? new Promise(r => { F.answer = () => r(new Response(JSON.stringify({ prompt: 'x', results: [
        { driver: 'claude_cli', model: 'claude-opus-5-6', duration_ms: 5200, reply_text: 'Cache the last answer and show it at once, then refresh it.\\n\\n1. Keep the reply in \`localStorage\` with its time.\\n2. Draw from it on load.\\n3. Ask again if it is over ten minutes old.' },
        { driver: 'codex_cli', model: 'gpt-6.1-sol', duration_ms: 4100, reply_text: 'Let the browser do it with a service worker.\\n\\n1. Serve the saved page first.\\n2. Fetch in the background.\\n3. Swap the numbers in when they arrive.' }] }), { headers: { 'content-type': 'application/json' } })); }) : real(u, o);
      F.run('compare.open', { text: 'How can the page open instantly on a slow connection?' });
      await new Promise(r => setTimeout(r, 200)); document.querySelectorAll('dialog input[type=checkbox]').forEach(i => { i.checked = ['claude_cli', 'codex_cli'].includes(i.value); }); document.activeElement.blur();`);
    await point('dialog [data-act="compare.run"]', false); await snap(0.7);
    await point('dialog [data-act="compare.run"]', true);
    await page(`document.querySelector('dialog [data-act="compare.run"]').click(); await new Promise(r => setTimeout(r, 200));`); await snap(0.5);
    await page('F.answer(); await new Promise(r => setTimeout(r, 300));'); await snap(3);
  },
  // Every theme on the same chat.
  async themes() {
    const total = await load();
    await page(`await F.run('preview.open', { path: F.st.prefs.folder + '/index.html' });`); await sleep(900);
    for (const id of ['temper', 'carbon', 'swiss', 'crt', 'dither', 'blueprint', 'ascii', 'swiss_dark']) {
      await page(`F.st.setPref({ theme: '${id}', scheme: {} }); F.look.applyLook();`); await upTo(total, false); await sleep(120); await snap(0.5);
    }
    await page(`F.st.setPref({ theme: 'temper', scheme: { temper: 2 } }); F.look.applyLook();`); await upTo(total, false); await sleep(120); await snap(0.5);
    await page(`F.st.setPref({ theme: 'temper', scheme: {} }); F.look.applyLook();`); await upTo(total, false); await sleep(120); await snap(2);
  },
  // Bringing chats over from other apps. Needs a home without imported chats.
  async import() {
    await page(`F.S.chats = []; await F.run('chat.new'); F.redraw();`); await sleep(300);
    await point('[data-act="import.open"]', false); await snap(0.45);
    await point('[data-act="import.open"]', true); await snap(0.12);
    await page(`F.run('import.open'); await new Promise(r => setTimeout(r, 900)); document.activeElement.blur();`); await snap(1.3);
    await point('#imp-all', false); await snap(0.4);
    await point('#imp-all', true); await snap(0.15);
    await page(`document.querySelector('#imp-all').click(); await new Promise(r => setTimeout(r, 900)); document.querySelector('dialog[open]')?.close();`); await snap(3);
  },
};

const want = process.argv.slice(2);
const names = ['import', 'ask', 'work', 'gate', 'agents', 'themes'].filter(x => !want.length || want.includes(x));
for (const name of names) {
  await open();
  if (name !== 'import') await importAll();
  start(name);
  try { await CLIPS[name](); console.log(name, clip.frames.length, 'frames,', clip.length, 's'); }
  catch (e) { console.log('FAILED', name, e.message); }
  writeFileSync(LIST, JSON.stringify(clips));
}
b.close();
process.exit(0);
