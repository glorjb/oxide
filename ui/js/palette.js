// Ctrl+K: find a chat, a command or a setting by typing.
import { html, relTime } from './util.js';
import { $, put, dialog, run, on } from './ui.js';
import { icon } from './icons.js';
import { S, AGENTS, chatTitle, active, prefs } from './state.js';
import { agentState } from './home.js';

const commands = () => [
  ['New chat', 'plus', 'chat.new'], ['Choose a folder', 'folder', 'folder.pick'], ['Import chats', 'import', 'import.open'], ['Compare agents', 'compare', 'compare.open', { text: '' }],
  ...[['changes', 'Changes', 'diff'], ['files', 'Files', 'folder'], ['preview', 'Preview', 'eye'], ['terminal', 'Terminal', 'term'], ['browser', 'Browser', 'globe'], ['plan', 'Plan and delegate', 'plan']].map(([t, l, i]) => ['Show ' + l.toLowerCase(), i, 'panel.tab', { tab: t }]),
  ...(active() ? [['Rename this chat', 'edit', 'chat.rename', { id: S.activeId }], ['Pin or unpin this chat', 'pin', 'chat.pin', { id: S.activeId }], ['Export this chat', 'export', 'chat.export', { id: S.activeId }], ['Shorten this chat’s history', 'compact', 'chat.compact'], ['Archive this chat', 'archive', 'chat.archive', { id: S.activeId }]] : []),
  ...Object.keys(AGENTS).filter(k => k !== active()?.driver && (k !== 'mock' || prefs.simulator) && agentState(k) === 'ready').map(k => ['Use ' + AGENTS[k].name, 'spark', 'agent.set', { driver: k }]),
  ...[['general', 'General'], ['agents', 'Agents and models'], ['usage', 'Usage'], ['assistants', 'Assistants'], ['look', 'Appearance and themes'], ['tools', 'Tools and MCP servers'], ['auto', 'Automations'], ['pc', 'PC control'], ['voice', 'Voice'], ['devices', 'Phone and server'], ['about', 'About and shortcuts']].map(([t, l]) => ['Settings: ' + l, 'gear', 'settings.open', { tab: t }]),
].map(([label, ic, act, data]) => ({ label, icon: ic, act, data }));

let box = null, found = [], at = 0;
function draw() {
  const q = $('#pal-in', box).value.trim().toLowerCase(), words = q.split(/\s+/).filter(Boolean);
  const hit = s => words.every(w => s.toLowerCase().includes(w));
  const chats = [...S.chats].sort((a, b) => String(b.updated_at).localeCompare(String(a.updated_at)))
    .filter(c => (q ? hit(chatTitle(c)) : !c.archived)).slice(0, q ? 8 : 5)
    .map(c => ({ label: chatTitle(c), note: relTime(c.updated_at), icon: 'compact', act: 'chat.open', data: { id: c.id }, chat: true }));
  const cmds = commands().filter(c => hit(c.label)).slice(0, q ? 10 : 9);
  found = q ? [...cmds, ...chats] : [...chats, ...cmds];
  at = Math.max(0, Math.min(at, found.length - 1));
  put($('#pal-list', box), html`${found.map((f, i) => html`<button type="button" role="option" id="pal-${i}" aria-selected="${String(!!(i === at))}" data-i="${i}">${f.chat ? html`<i class="dot"></i>` : icon(f.icon)}<span>${f.label}</span>${f.note ? html`<small>${f.note}</small>` : ''}</button>`)}${found.length ? '' : html`<p class="empty">Nothing matches.</p>`}`);
  $('#pal-in', box).setAttribute('aria-activedescendant', 'pal-' + at);
  $(`#pal-${at}`, box)?.scrollIntoView({ block: 'nearest' });
}
const go = i => { const f = found[i]; box.close(); if (f) run(f.act, f.data || {}); };

on({
  'palette.open': () => {
    if (box) { box.close(); return; }
    at = 0;
    box = dialog({ title: 'Find anything', cls: 'palette', body: html`<input id="pal-in" type="text" placeholder="Find a chat, command or setting" aria-label="Find" role="combobox" aria-expanded="true" aria-controls="pal-list" autocomplete="off" autofocus><div id="pal-list" role="listbox"></div>`, onClose: () => { box = null; } });
    const input = $('#pal-in', box);
    input.addEventListener('input', () => { at = 0; draw(); });
    box.addEventListener('keydown', ev => {
      if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') { ev.preventDefault(); at = (at + (ev.key === 'ArrowDown' ? 1 : -1) + found.length) % Math.max(1, found.length); draw(); }
      if (ev.key === 'Enter') { ev.preventDefault(); go(at); }
    });
    $('#pal-list', box).addEventListener('click', ev => { const b = ev.target.closest('[data-i]'); if (b) go(Number(b.dataset.i)); });
    draw();
  },
});
