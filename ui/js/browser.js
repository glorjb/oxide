// The agents' browser: a separate headless Edge or Chrome, watched and driven from here.
import { api, socket } from './api.js';
import { html } from './util.js';
import { $, put, on } from './ui.js';
import { icon } from './icons.js';
import { S, redraw } from './state.js';
import { registerTab, showPanel, bodyOf } from './panel.js';

const W = { ws: null, url: '', title: '', running: false, error: '', frame: '', off: true };

function connect() {
  if (W.ws && W.ws.readyState <= 1) return;
  const ws = W.ws = socket('/api/browser/ws');
  W.error = '';
  ws.onmessage = e => {
    const m = JSON.parse(e.data);
    if (m.type === 'frame') {
      const first = !W.frame;
      W.frame = 'data:image/jpeg;base64,' + m.data;
      const img = $('.web-view img');
      if (img) img.src = W.frame;
      if (first) status();
    } else if (m.type === 'state') { Object.assign(W, { running: m.running, url: m.url, title: m.title }); status(); }
    else if (m.type === 'error') { W.error = m.message; status(); }
  };
  ws.onclose = () => { if (W.ws === ws) W.ws = null; };
}
const disconnect = () => { const ws = W.ws; W.ws = null; ws?.close(); };
function send(msg) {
  W.off = false;
  if (W.ws?.readyState === 1) W.ws.send(JSON.stringify(msg));
  else { connect(); W.ws.addEventListener('open', () => W.ws?.send(JSON.stringify(msg)), { once: true }); }
}

function status() {
  const host = bodyOf('browser');
  if (!host) return;
  const input = $('#web-url', host);
  if (document.activeElement !== input && W.url) input.value = W.url === 'about:blank' ? '' : W.url;
  $('.web-note', host).textContent = W.error || (W.running ? W.title : '');
  $('.web-view', host).classList.toggle('live', !!W.frame);
  $('[data-act="web.stop"]', host).hidden = W.off;
}

const KEYS = ['Enter', 'Tab', 'Backspace', 'Escape', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Delete'];
registerTab('browser', {
  label: 'Browser', icon: 'globe',
  mount: host => {
    put(host, html`<form class="web-bar"><button type="button" class="icon-btn" data-act="web.nav" data-type="back" aria-label="Back">${icon('back')}</button><button type="button" class="icon-btn" data-act="web.nav" data-type="forward" aria-label="Forward">${icon('forward')}</button><button type="button" class="icon-btn" data-act="web.nav" data-type="reload" aria-label="Reload">${icon('retry')}</button>
        <input id="web-url" placeholder="Address, or localhost:3000" aria-label="Address" autocomplete="off" spellcheck="false"><button type="button" class="btn sm" data-act="web.stop" hidden>Close</button></form>
      <div class="web-ports"></div><p class="web-note hint" role="status"></p>
      <div class="web-view" tabindex="0" aria-label="Page"><img alt="" draggable="false"><div class="empty-panel">${icon('globe', 28)}<p>A clean browser that you and your agents share. It has none of your logins. Agents ask before they open pages, click or type.</p></div></div>`);
    $('form', host).addEventListener('submit', ev => { ev.preventDefault(); const url = $('#web-url').value.trim(); if (url) send({ type: 'navigate', url }); });
    const box = $('.web-view', host), img = $('img', box);
    if (W.frame) img.src = W.frame;
    box.addEventListener('click', ev => {
      box.focus();
      if (!W.frame) return;
      const r = img.getBoundingClientRect();
      send({ type: 'click', x: (ev.clientX - r.left) / r.width, y: (ev.clientY - r.top) / r.height });
    });
    box.addEventListener('wheel', ev => { if (W.frame) { ev.preventDefault(); send({ type: 'scroll', dy: ev.deltaY }); } }, { passive: false });
    box.addEventListener('keydown', ev => {
      if (!W.frame || ev.ctrlKey || ev.metaKey || ev.altKey) return;
      if (KEYS.includes(ev.key)) { ev.preventDefault(); send({ type: 'key', key: ev.key }); }
      else if (ev.key.length === 1) { ev.preventDefault(); send({ type: 'type', text: ev.key }); }
    });
    if (!W.off) connect();
    ports(host); status();
    api('/ports').then(p => { S.ports = p; ports(host); }).catch(() => {});
  },
  update: host => ports(host),
  unmount: disconnect,
});
function ports(host) {
  put($('.web-ports', host), html`${S.ports.map(p => html`<button class="chip" data-act="web.open" data-url="${p.url}">${icon('globe', 14)}${p.label || 'localhost'} ${p.port}</button>`)}`);
}
export function openWeb(url) { showPanel('browser'); send({ type: 'navigate', url }); }
on({
  'web.nav': d => send({ type: d.type }),
  'web.open': d => openWeb(d.url),
  'web.stop': async () => {
    disconnect();
    await api('/browser/close', { method: 'POST' }).catch(() => {});
    Object.assign(W, { running: false, url: '', title: '', frame: '', off: true, error: '' });
    $('.web-view img')?.removeAttribute('src');
    if ($('#web-url')) $('#web-url').value = '';
    status(); redraw('panel');
  },
});
