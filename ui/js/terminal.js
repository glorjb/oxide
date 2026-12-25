// Real shells (xterm.js over a WebSocket). Their elements live outside the panel's markup and
// are moved into place, so a shell keeps running while the panel shows something else.
import { api, socket } from './api.js';
import { html, cleanPath } from './util.js';
import { $, put, on, toast } from './ui.js';
import { icon } from './icons.js';
import { current, chatDir } from './state.js';
import { registerTab, showPanel, bodyOf } from './panel.js';

const terms = new Map();
let at = null, observer = null;

function colours() {
  const css = getComputedStyle(document.body), v = n => css.getPropertyValue(n).trim();
  const ctx = document.createElement('canvas').getContext('2d');
  const flat = c => { ctx.fillStyle = '#888'; ctx.fillStyle = c; return ctx.fillStyle; };
  return { background: flat(v('--bg')), foreground: flat(v('--fg')), cursor: flat(v('--primary')), cursorAccent: flat(v('--bg')), selectionBackground: flat(v('--primary')).slice(0, 7) + '55' };
}
export const recolourTerminals = () => terms.forEach(t => { t.term.options.theme = colours(); });

/** xterm is the one big script, so it loads when the first terminal opens. */
let library = null;
const script = src => new Promise((ok, no) => {
  const s = document.createElement('script');
  s.src = src; s.onload = ok; s.onerror = () => no(new Error('The terminal could not load'));
  document.head.append(s);
});
const loadLibrary = () => (library ||= script('/vendor/xterm/xterm.js').then(() => script('/vendor/xterm/addon-fit.js')));

function attach(info) {
  const Term = window.Terminal?.Terminal || window.Terminal, Fit = window.FitAddon?.FitAddon || window.FitAddon;
  const el = document.createElement('div');
  el.className = 'term-el';
  const term = new Term({ fontFamily: getComputedStyle(document.body).getPropertyValue('--mono').trim(), fontSize: 13, cursorBlink: true, scrollback: 5000, theme: colours() });
  const fit = new Fit();
  term.loadAddon(fit);
  const ws = socket(`/api/term/${info.id}/ws`);
  const t = { info, term, fit, el, ws, opened: false, dead: !info.alive };
  const send = m => { if (ws.readyState === 1) ws.send(JSON.stringify(m)); };
  ws.binaryType = 'arraybuffer';
  ws.onopen = () => send({ type: 'resize', cols: term.cols, rows: term.rows });
  ws.onmessage = e => term.write(typeof e.data === 'string' ? e.data : new Uint8Array(e.data));
  ws.onclose = () => { t.dead = true; drawTabs(); };
  term.onData(data => send({ type: 'input', data }));
  term.onResize(({ cols, rows }) => send({ type: 'resize', cols, rows }));
  terms.set(info.id, t);
}

async function sync() {
  await loadLibrary();
  // Agents open terminals of their own, so ask every time.
  const list = await api('/term');
  list.filter(i => !terms.has(i.id)).forEach(attach);
  if (!terms.has(at)) at = list[0]?.id || null;
}
async function create() {
  await loadLibrary();
  const info = await api('/term', { body: { cwd: chatDir(current()) || null, cols: 100, rows: 30 } });
  attach(info);
  at = info.id;
}

function drawTabs() {
  const host = bodyOf('terminal');
  if (!host) return;
  put($('.subtabs', host), html`${[...terms.values()].map(t => html`<span class="subtab ${t.info.id === at ? 'on' : ''} ${t.dead ? 'dead' : ''}"><button data-act="term.pick" data-id="${t.info.id}" title="${cleanPath(t.info.cwd)}">${t.info.title}</button><button class="x" data-act="term.close" data-id="${t.info.id}" aria-label="Close ${t.info.title}">${icon('close', 12)}</button></span>`)}
    <button class="icon-btn" data-act="term.new" title="New terminal in this chat’s folder" aria-label="New terminal">${icon('plus')}</button>`);
}
function place(focus = true) {
  const host = bodyOf('terminal');
  if (!host) return;
  drawTabs();
  const slot = $('.term-slot', host), t = terms.get(at);
  slot.replaceChildren();
  if (!t) { put(slot, html`<p class="empty">No terminal open.</p>`); return; }
  slot.append(t.el);
  if (!t.opened) { t.term.open(t.el); t.opened = true; }
  observer?.disconnect();
  observer = new ResizeObserver(() => { try { t.fit.fit(); } catch { /* hidden */ } });
  observer.observe(slot);
  if (focus) t.term.focus();
}

registerTab('terminal', {
  label: 'Terminal', icon: 'term',
  mount: async host => {
    put(host, html`<div class="subtabs"></div><div class="term-slot"><p class="empty">Starting a shell…</p></div>`);
    try { await sync(); if (!terms.size) await create(); place(); } catch (e) { put($('.term-slot', host), html`<p class="empty">${e.message}</p>`); }
  },
  unmount: () => { observer?.disconnect(); terms.forEach(t => t.el.remove()); },
});

/** Pastes into the terminal. The user presses Enter, so nothing runs by itself. */
export async function pasteInTerminal(text) {
  if (!terms.size) { await sync(); if (!terms.size) await create(); }
  showPanel('terminal');
  const t = terms.get(at) || [...terms.values()][0];
  const send = () => t.ws.send(JSON.stringify({ type: 'input', data: text.replace(/\r?\n/g, '\r').replace(/\r+$/, '') }));
  if (t.ws.readyState === 1) send(); else t.ws.addEventListener('open', send, { once: true });
  toast('Pasted. Press Enter in the terminal to run it');
}
on({
  'term.new': async () => { await create(); place(); },
  'term.pick': d => { at = d.id; place(); },
  'term.close': async d => {
    await api(`/term/${d.id}`, { method: 'DELETE' }).catch(() => {});
    const t = terms.get(d.id);
    if (t) { t.ws.close(); t.term.dispose(); t.el.remove(); terms.delete(d.id); }
    if (at === d.id) at = [...terms.keys()].pop() || null;
    place(false);
  },
  'code.term': (d, el) => pasteInTerminal($('pre', el.closest('.code')).textContent),
  'text.term': d => pasteInTerminal(d.text),
});
