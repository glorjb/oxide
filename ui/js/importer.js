// Bring chats over from other agent apps on this PC. The originals are only read.
import { api } from './api.js';
import { html, raw, baseName, relTime, plural } from './util.js';
import { $, $$, put, on, dialog, toast } from './ui.js';
import { APPS, appName, redraw, S, upsertChat, chatById } from './state.js';

let box = null, found = [], app = '', q = '';
const LIMIT = 200;
const matches = () => found.filter(c => (!app || c.app === app) && (!q || `${c.title} ${c.project_dir || ''}`.toLowerCase().includes(q)));

function list() {
  const all = matches();
  put($('#imp-list', box), html`${all.slice(0, LIMIT).map(c => html`<label class="imp ${c.imported_as && !c.stale ? 'done' : ''}">
      <input type="checkbox" value="${c.app + '\n' + c.external_id}" ${raw(c.imported_as && !c.stale ? 'disabled' : '')}>
      <span><strong>${c.title || 'Untitled'}</strong><small>${appName(c.app)}${c.project_dir ? ', ' + baseName(c.project_dir) : ''}, ${plural(c.messages, 'message')}, ${relTime(c.updated_at)}</small></span>
      ${c.imported_as ? html`<em>${c.stale ? 'has newer messages' : 'imported'}</em>` : ''}</label>`)}
    ${all.length > LIMIT ? html`<p class="hint">Showing the newest ${LIMIT} of ${all.length}. Search to narrow it down; “Import all” takes every one.</p>` : ''}
    ${all.length ? '' : html`<p class="empty">${found.length ? 'Nothing matches.' : 'No chats from other apps were found on this PC.'}</p>`}`);
  count();
}
function count() {
  const n = $$('#imp-list input:checked', box).length, all = matches().filter(c => !c.imported_as || c.stale).length;
  $('#imp-some', box).disabled = !n;
  $('#imp-some', box).textContent = n ? `Import ${n} selected` : 'Import selected';
  $('#imp-all', box).disabled = !all;
  $('#imp-all', box).textContent = `Import all ${all || ''}`.trim();
}

async function bring(items) {
  $$('footer button', box).forEach(b => { b.disabled = true; });
  const total = items.length;
  let created = 0, updated = 0;
  const failed = [];
  try {
    // In portions, so a long import shows progress and can be stopped by closing the window.
    for (let i = 0; i < total && box?.open; i += 100) {
      $('#imp-note', box).textContent = `Importing ${Math.min(i + 100, total)} of ${total}…`;
      const r = await api('/import', { body: { items: items.slice(i, i + 100), all: false } });
      created += r.created; updated += r.updated; failed.push(...(r.failed || []));
    }
    S.chats = await api('/sessions');
    toast(`${plural(created, 'chat')} imported${updated ? `, ${updated} updated` : ''}${failed.length ? `, ${failed.length} could not be read` : ''}`);
    redraw();
    if (box?.open && !failed.length) box.close();
    else if (box?.open) { $('#imp-note', box).textContent = `${failed.length} could not be read. The rest are in your list.`; await scan(); }
  } catch (e) { if (box?.open) { $('#imp-note', box).textContent = e.message; count(); } else throw e; }
}

async function scan() {
  found = await api('/import/scan');
  found.sort((a, b) => String(b.updated_at).localeCompare(String(a.updated_at)));
  if (!box) return;
  const apps = [...new Set(found.map(c => c.app))];
  put($('#imp-apps', box), html`<option value="">All apps (${found.length})</option>${apps.map(a => html`<option value="${a}">${appName(a)} (${found.filter(c => c.app === a).length})</option>`)}`);
  list();
}

on({
  'import.open': async () => {
    app = ''; q = ''; found = [];
    box = dialog({
      title: 'Import chats', cls: 'big',
      body: html`<p class="hint">Reads chats from ${Object.values(APPS).join(', ')} on this PC. The originals stay as they are, and you can import again later to fetch newer messages.</p>
        <div class="row"><input id="imp-q" type="search" placeholder="Search by title or folder" data-input="import.filter" aria-label="Search"><select id="imp-apps" data-change="import.filter" aria-label="App"><option value="">All apps</option></select></div>
        <div id="imp-list" class="imp-list" data-change="import.count"><div class="working"><span>Looking for chats. The first time can take a moment</span></div></div>`,
      foot: html`<span id="imp-note" class="hint grow" role="status"></span><button type="button" class="btn" id="imp-all" data-act="import.all" disabled>Import all</button><button type="button" class="btn primary" id="imp-some" data-act="import.some" disabled>Import selected</button>`,
      onClose: () => { box = null; },
    });
    try { await scan(); } catch (e) { if (box) put($('#imp-list', box), html`<p class="bad">${e.message}</p>`); }
  },
  'import.filter': () => { app = $('#imp-apps', box).value; q = $('#imp-q', box).value.trim().toLowerCase(); list(); },
  'import.count': count,
  'import.some': () => bring($$('#imp-list input:checked', box).map(i => { const [a, id] = i.value.split('\n'); return { app: a, external_id: id }; })),
  'import.all': () => bring(matches().filter(c => !c.imported_as || c.stale).map(c => ({ app: c.app, external_id: c.external_id }))),
  'import.sync': async d => {
    const c = chatById(d.id);
    const r = await api('/import', { body: { items: [{ app: c.source.app, external_id: c.source.external_id }], all: false } });
    if (r.failed?.length) throw new Error('The original chat could not be read');
    upsertChat(await api(`/sessions/${c.id}`));
    toast(r.updated ? 'Newer messages added' : 'Already up to date');
    redraw('chat', 'sidebar');
  },
});
