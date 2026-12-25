// What a new chat shows before its first message: where it works, who helps, and anything
// that still needs setting up.
import { api } from './api.js';
import { html, baseName, cleanPath, samePath, slashes } from './util.js';
import { $, put, on, menu, toast } from './ui.js';
import { icon, avatar } from './icons.js';
import { S, AGENTS, prefs, setPref, redraw, assistantOf, current, active, knownFolders, quotaOf, upsertChat, chatDir } from './state.js';

/** Is this agent usable: 'ready', 'signin', 'missing' (no CLI) or 'key' (no key or URL)? */
export function agentState(driver) {
  if (driver === 'auto' || driver === 'mock') return 'ready';
  const q = quotaOf(driver);
  if (!q?.connected) return AGENTS[driver]?.kind === 'cli' ? 'missing' : 'key';
  return S.signIn[driver] === false ? 'signin' : 'ready';
}

function setupNote() {
  if (!S.quotas.length) return '';
  const cli = Object.keys(AGENTS).filter(d => AGENTS[d].kind === 'cli');
  const ready = Object.keys(AGENTS).filter(d => !['auto', 'mock'].includes(d) && agentState(d) === 'ready');
  const signin = cli.filter(d => agentState(d) === 'signin');
  if (ready.length) {
    return S.chats.length ? '' : html`<div class="setup"><p>Found on this PC: ${ready.map(d => AGENTS[d].name).join(', ')}. You can bring your earlier chats along too.</p><button class="btn" data-act="import.open">${icon('import')}Import chats</button></div>`;
  }
  return html`<div class="setup"><p>${signin.length ? 'Sign in to an agent to start. Each one uses the subscription you already have.' : 'Oxide works with coding agents installed on this PC. Install one to start, or add an API key.'}</p>
    ${(signin.length ? signin : ['claude_cli', 'codex_cli', 'gemini_cli']).map(d => html`<button class="btn" data-act="text.term" data-text="${signin.length ? AGENTS[d].signIn : AGENTS[d].install}">${signin.length ? 'Sign in to' : 'Install'} ${AGENTS[d].name}</button>`)}
    <button class="btn quiet" data-act="settings.open" data-tab="agents">Add an API key</button></div>`;
}

let showAll = false;
/** Assistants in the order they are likely to be wanted: last used, then the rest. */
function assistantsByUse() {
  const last = {};
  for (const c of S.chats) { const id = S.links[c.id]; if (id && !(last[id] > c.updated_at)) last[id] = c.updated_at; }
  return [...S.assistants].sort((a, b) => String(last[b.id] || '').localeCompare(String(last[a.id] || '')));
}

export function drawHome(host) {
  const d = S.draft, a = assistantOf(d);
  const key = JSON.stringify([showAll, d.repo_path, d.assistant, S.assistants.length, S.chats.length > 0, S.quotas.map(q => q.connected), S.signIn]);
  if (host.firstElementChild?.dataset.key === key) return;
  const folder = html`<button class="link folder" data-act="folder.menu" aria-haspopup="menu">${icon('folder', 15)}${d.repo_path ? baseName(d.repo_path) : 'your home folder'}${icon('chevron', 14)}</button>`;
  put(host, a ? html`<div class="home" data-key="${key}">
      <div class="home-assistant">${avatar(a.avatar, 56)}<div><h2>${a.name}</h2><p>${a.tagline || a.specialty}</p></div></div>
      <p class="home-where">Works in ${folder}</p>
      <div class="starters">${(a.starters || []).map(t => html`<button data-act="home.starter" data-text="${t}">${t}</button>`)}</div>
      <button class="link" data-act="assistant.pick" data-id="">Start without an assistant</button></div>`
    : html`<div class="home" data-key="${key}">
      <h2>What are we working on?</h2>
      <p class="home-where">In ${folder}</p>
      ${setupNote()}
      <div class="home-list"><div class="home-list-head"><h3>Start with an assistant</h3><button class="btn sm quiet" data-act="assistant.edit" data-id="">${icon('plus', 14)}New assistant</button></div>
        <div class="assistants">${assistantsByUse().slice(0, showAll ? undefined : 6).map(x => html`<button data-act="assistant.pick" data-id="${x.id}" title="${x.tagline || ''}">${avatar(x.avatar, 32)}<span><strong>${x.name}</strong><small>${x.specialty || 'Assistant'}</small></span></button>`)}</div>
        ${S.assistants.length > 6 ? html`<button class="link" data-act="home.all">${showAll ? 'Show fewer' : `Show all ${S.assistants.length}`}</button>` : ''}</div></div>`);
}

/** Changes the folder of the open chat, or of the one being written. */
export async function setFolder(path) {
  const c = active();
  if (c) upsertChat(await api(`/sessions/${c.id}/repo`, { body: { repo_path: path } }));
  else { S.draft.repo_path = path; setPref({ folder: path }); }
  redraw();
  const { loadPrompts } = await import('./composer.js');
  loadPrompts();
}

on({
  'home.all': () => { showAll = !showAll; redraw('chat'); },
  'folder.menu': (d, el) => {
    const now = chatDir(current());
    menu(el, [
      ...knownFolders().map(p => ({ label: baseName(p), note: slashes(p), on: samePath(p, now), act: 'folder.set', data: { path: p } })),
      knownFolders().length ? '-' : null,
      { label: 'Choose a folder', icon: 'folder', act: 'folder.pick' },
      active() ? null : { label: 'Your home folder', icon: 'pc', act: 'folder.set', data: { path: '' } },
    ], { wide: true });
  },
  'folder.set': d => setFolder(d.path),
  'folder.pick': async () => {
    const r = await api('/fs/pick-folder', { method: 'POST' });
    if (!r?.path) return;
    const path = cleanPath(r.path);
    if (!S.workspaces.some(w => samePath(w.path, path))) {
      await api('/workspaces', { body: { path } }).catch(() => {});
      S.workspaces = await api('/workspaces').catch(() => S.workspaces);
    }
    await setFolder(path);
  },
  'home.starter': d => { const p = $('#prompt'); p.value = d.text; p.dispatchEvent(new Event('input', { bubbles: true })); p.focus(); },
  'assistant.pick': d => {
    const a = S.assistants.find(x => x.id === d.id);
    if (!S.draft) return;
    S.draft.assistant = a?.id || null;
    if (a?.driver && a.driver !== 'auto' && agentState(a.driver) === 'ready') S.draft.driver = a.driver;
    else S.draft.driver = prefs.agent;
    S.draft.model = a?.model && a.model !== 'default' ? a.model : prefs.model[S.draft.driver] || null;
    if (a && a.driver !== 'auto' && agentState(a.driver) !== 'ready') toast(`${a.name} prefers ${AGENTS[a.driver]?.name}, which is not set up, so ${AGENTS[S.draft.driver].name} is used`);
    redraw('chat');
    $('#prompt')?.focus();
  },
});
