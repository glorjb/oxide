// Files shown beside the chat: web pages, images, PDF, Markdown, tables, Office and diagrams.
// The daemon serves them under a short-lived token that only opens this chat's folder, and
// web pages run in a sandboxed frame that cannot reach Oxide.
import { api } from './api.js';
import { html, baseName, slashes, previewKind, parseCsv, relativeTo } from './util.js';
import { markdown } from './markdown.js';
import { $, put, on, toast } from './ui.js';
import { icon } from './icons.js';
import { S, active, chatDir } from './state.js';
import { diagramSvg, svgUrl, drawDiagrams } from './diagram.js';
import { registerTab, showPanel, bodyOf } from './panel.js';

const V = { chat: null, token: null, base: '', root: '', files: [], at: -1 };
const file = () => V.files[V.at];

async function access(force) {
  const c = active();
  if (!c) throw new Error('Open a chat to preview its files');
  if (!force && V.token && V.chat === c.id) return;
  const r = await api('/preview/token', { body: { session: c.id } });
  if (V.chat !== c.id) { V.files = []; V.at = -1; }
  Object.assign(V, { chat: c.id, token: r.token, base: r.base, root: slashes(r.root) });
}
const urlOf = f => V.base + f.path.split('/').map(encodeURIComponent).join('/') + '?n=' + f.stamp;

export async function openPreview(path) {
  await access();
  const rel = relativeTo(V.root, path) ?? relativeTo(chatDir(active()), path);
  if (rel === null) { toast('Only files inside this chat’s folder can be previewed', 'error'); return; }
  let i = V.files.findIndex(f => f.path === rel);
  if (i < 0) i = V.files.push({ path: rel, name: baseName(rel), kind: previewKind(rel) || 'text' }) - 1;
  V.files[i].stamp = Date.now();
  V.at = i;
  showPanel('preview');
  draw();
}

function draw() {
  const host = bodyOf('preview');
  if (!host) return;
  if (V.chat && V.chat !== S.activeId) { V.files = []; V.at = -1; V.token = null; V.chat = null; }
  const f = file();
  if (!f) { put(host, html`<div class="empty-panel">${icon('eye', 28)}<p>Files an agent makes open here. Click a file under a reply, or pick one in Files.</p></div>`); return; }
  put(host, html`<div class="pv">
    <div class="subtabs">${V.files.map((x, i) => html`<span class="subtab ${i === V.at ? 'on' : ''}"><button data-act="pv.pick" data-i="${i}" title="${x.path || x.name}">${x.name}</button><button class="x" data-act="pv.close" data-i="${i}" aria-label="Close ${x.name}">${icon('close', 12)}</button></span>`)}</div>
    ${f.kind === 'diagram' ? '' : html`<div class="toolbar"><button class="btn sm quiet" data-act="pv.reload">${icon('retry', 14)}Reload</button><button class="btn sm quiet" data-act="pv.app">${icon('external', 14)}Open in its app</button><button class="btn sm quiet" data-act="folder.reveal" data-path="${V.root + '/' + f.path}">${icon('folder', 14)}Show in folder</button></div>`}
    <div class="pv-body" id="pv-body"></div></div>`);
  fill(f, $('#pv-body', host));
}

async function fill(f, host) {
  const still = () => file() === f && host.isConnected;
  const show = markup => { if (still()) put(host, markup); };
  try {
    if (f.kind === 'html') return show(html`<iframe sandbox="allow-scripts" referrerpolicy="no-referrer" src="${urlOf(f)}" title="${f.name}"></iframe>`);
    if (f.kind === 'pdf') return show(html`<iframe src="${urlOf(f)}" title="${f.name}"></iframe>`);
    if (f.kind === 'image') return show(html`<button class="pv-img" data-act="pv.zoom" title="Click to switch between fit and full size"><img src="${urlOf(f)}" alt="${f.name}"></button>`);
    show(html`<p class="empty">${f.kind === 'office' ? 'Converting with LibreOffice…' : 'Loading…'}</p>`);
    if (f.kind === 'diagram') return show(html`<button class="pv-img" data-act="pv.zoom"><img src="${svgUrl(await diagramSvg(f.code))}" alt="Diagram"></button>`);
    if (f.kind === 'office') {
      const r = await api('/preview/convert', { body: { token: V.token, path: f.path } });
      return show(html`<iframe src="${r.url}" title="${f.name}"></iframe>`);
    }
    const res = await fetch(urlOf(f), { cache: 'no-store' });
    if (!res.ok) throw new Error(res.status === 404 ? 'This file does not exist (any more)' : (await res.json().catch(() => ({}))).error || res.statusText);
    const text = await res.text();
    if (f.kind === 'md') { show(html`<div class="md doc">${markdown(text)}</div>`); if (still()) drawDiagrams(host); return; }
    if (f.kind === 'csv') {
      const rows = parseCsv(text, /\.tsv$/i.test(f.path) ? '\t' : null), [head = [], ...rest] = rows.slice(0, 1001);
      return show(html`<div class="tbl sheet"><table><thead><tr>${head.map(c => html`<th>${c}</th>`)}</tr></thead><tbody>${rest.map(r => html`<tr>${r.map(c => html`<td>${c}</td>`)}</tr>`)}</tbody></table></div>${rows.length > 1001 ? html`<p class="hint">Showing the first 1000 rows.</p>` : ''}`);
    }
    show(html`<pre class="plain">${text.slice(0, 400000)}</pre>`);
  } catch (e) {
    const office = /LibreOffice to preview/i.test(e.message);
    show(html`<div class="empty-panel"><p>${office ? 'Word, PowerPoint and Excel files are shown with LibreOffice, which is free. Install it from libreoffice.org, then reload.' : e.message}</p>${f.kind === 'diagram' ? '' : html`<button class="btn" data-act="pv.app">Open in its app</button>`}</div>`);
  }
}

registerTab('preview', { label: 'Preview', icon: 'eye', mount: draw, update: () => { if (V.chat && V.chat !== S.activeId) draw(); } });
on({
  'preview.open': d => openPreview(d.path),
  'diagram.open': (d, el) => {
    V.chat ||= S.activeId;
    V.at = V.files.push({ kind: 'diagram', name: 'Diagram', code: $('pre', el.closest('.mmd')).textContent }) - 1;
    showPanel('preview'); draw();
  },
  'pv.pick': d => { V.at = Number(d.i); draw(); },
  'pv.close': d => { V.files.splice(Number(d.i), 1); V.at = Math.min(V.at >= Number(d.i) ? Math.max(0, V.at - 1) : V.at, V.files.length - 1); draw(); },
  'pv.reload': async () => { await access(true); file().stamp = Date.now(); draw(); },
  'pv.zoom': (d, el) => el.classList.toggle('full'),
  'pv.app': async () => { await api('/preview/open', { body: { token: V.token, path: file().path } }); toast('Opened in its app'); },
});
