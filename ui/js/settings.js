// Settings. One page per topic; each page loads what it needs when it opens and saves as you go.
import { api } from './api.js';
import { html, raw, baseName, cleanPath, countdown, relTime, plural, slashes } from './util.js';
import { $, $$, put, on, dialog, confirmBox, toast } from './ui.js';
import { icon, avatar, AVATARS } from './icons.js';
import { S, AGENTS, PERMISSIONS, prefs, setPref, view, redraw, agentName, chatById, current, chatDir, here } from './state.js';
import { THEMES } from './themes.js';
import { applyLook, allThemes, BACKDROPS } from './look.js';
import { agentState } from './home.js';
import { meter } from './sidebar.js';

const PAGES = [
  ['general', 'General', 'sliders'], ['agents', 'Agents and models', 'spark'], ['usage', 'Usage', 'gauge'], ['assistants', 'Assistants', 'robot'],
  ['look', 'Appearance', 'palette'], ['tools', 'Tools', 'plug'], ['auto', 'Automations', 'clock'], ['pc', 'PC control', 'pc'], ['voice', 'Voice', 'mic'],
  ['devices', 'Phone and server', 'phone'], ['about', 'About', 'info'],
];

/* ---------- Form pieces ---------- */
const row = (label, control, note = '') => html`<div class="set"><div><strong>${label}</strong>${note ? html`<small>${note}</small>` : ''}</div><div class="set-c">${control}</div></div>`;
const toggle = (act, on, label, data = {}) => html`<button role="switch" aria-checked="${String(!!(!!on))}" aria-label="${label}" class="switch" data-act="${act}" ${Object.entries(data).map(([k, v]) => html` data-${k}="${v}"`)}><i></i></button>`;
const select = (act, value, options, label, data = {}) => html`<select data-change="${act}" aria-label="${label}" ${Object.entries(data).map(([k, v]) => html` data-${k}="${v}"`)}>${options.map(([v, l]) => html`<option value="${v}" ${raw(String(v) === String(value) ? 'selected' : '')}>${l}</option>`)}</select>`;
const pref = (key, label, note) => row(label, toggle('pref.flip', prefs[key], label, { key }), note);
const field = (id, label, value, attrs = '', note = '') => html`<label class="field"><span>${label}</span><input id="${id}" value="${value ?? ''}" ${raw(attrs)}>${note ? html`<small>${note}</small>` : ''}</label>`;
const agentOptions = extra => [...(extra || []), ...Object.entries(AGENTS).filter(([k]) => k !== 'mock' || prefs.simulator).map(([k, a]) => [k, a.name])];
const SECRET = 'type="password" autocomplete="off" spellcheck="false"';

const X = { caps: null, devices: [], remote: null, pair: null };

/* ---------- Pages ---------- */
const DRAW = {
  general: () => html`<h2>General</h2>
    ${row('New chats use', select('pref.set', prefs.agent, agentOptions(), 'Default agent', { key: 'agent' }), 'You can switch agents in the middle of a chat.')}
    ${row('Permissions', select('pref.set', prefs.permission, Object.entries(PERMISSIONS).filter(([k]) => k !== 'full_auto').map(([k, p]) => [k, p.name]), 'Default permissions', { key: 'permission' }), PERMISSIONS[prefs.permission].about + '.')}
    ${pref('isolate', 'Work in a separate copy', 'In git folders, each new chat gets its own copy. Your files change only when you merge.')}
    ${pref('notify', 'Notifications', 'When a chat finishes or needs you while Oxide is in the background.')}
    ${pref('chime', 'Sound when a chat finishes', '')}
    ${S.autostart?.supported ? row('Start with Windows', toggle('autostart.flip', S.autostart.enabled, 'Start with Windows'), 'Oxide waits in the tray, so automations and your phone keep working.') : ''}
    ${row('Chats from other apps', html`<button class="btn" data-act="import.open">${icon('import')}Import chats</button>`, 'Claude Code, Codex, Gemini CLI, Antigravity and OpenCode.')}`,

  agents: () => {
    const p = S.providers || {};
    const state = { ready: 'Ready', signin: 'Not signed in', missing: 'Not installed' };
    return html`<h2>Agents and models</h2>
      <h3>Agents on this PC</h3><p class="hint">These use the subscriptions you already have. Oxide never sees your password.</p>
      ${Object.entries(AGENTS).filter(([, a]) => a.kind === 'cli').map(([k, a]) => {
        const st = agentState(k), q = S.quotas.find(x => x.driver === k);
        return row(a.name, st === 'signin' ? html`<button class="btn" data-act="text.term" data-text="${a.signIn}">Sign in</button>` : st === 'missing' && a.install ? html`<button class="btn" data-act="text.term" data-text="${a.install}">Install</button>` : html`<span class="state ${st}">${state[st]}</span>`,
          st === 'ready' ? q?.binary_path : st === 'signin' ? 'Opens the terminal with the sign-in command.' : a.install ? 'Puts the install command in the terminal. You press Enter.' : 'Install it from its own website.');
      })}
      <h3>API keys and local models</h3><p class="hint">Keys are kept in the Windows credential store. A saved key shows as dots.</p>
      <div class="form" id="prov">
        ${field('groq_api_key', 'Groq key', p.groq_api_key, SECRET)}${field('groq_model', 'Groq model', p.groq_model)}
        ${field('openai_api_key', 'OpenAI-compatible key', p.openai_api_key, SECRET)}${field('openai_base_url', 'OpenAI-compatible address', p.openai_base_url)}${field('openai_model', 'OpenAI-compatible model', p.openai_model)}
        ${field('gemini_api_key', 'Gemini key', p.gemini_api_key, SECRET, 'Used for cloud speech.')}
        ${field('local_base_url', 'Local model address', p.local_base_url, '', 'Ollama, LM Studio, vLLM or llama.cpp.')}${field('local_model', 'Local model', p.local_model)}
      </div>
      <h3>Models for agents</h3><p class="hint">Leave empty to use each agent's own default.</p>
      <div class="form">${field('claude_model', 'Claude Code', p.claude_model, 'list="m-claude"')}${field('codex_model', 'Codex', p.codex_model, 'list="m-codex"')}${field('gemini_model', 'Gemini CLI', p.gemini_model, 'list="m-gemini"')}</div>
      ${[['m-claude', 'claude_cli'], ['m-codex', 'codex_cli'], ['m-gemini', 'gemini_cli']].map(([id, d]) => html`<datalist id="${id}">${(S.models[d] || []).map(m => html`<option value="${m}"></option>`)}</datalist>`)}
      <button class="btn primary" data-act="providers.save">Save</button>
      <h3>Order for Auto</h3><p class="hint">Auto uses the first one that is set up and has quota left, and moves on when one runs out.</p>
      <ol class="order">${(p.auto_fallback_order || []).map((d, i, all) => html`<li><span>${agentName(d)}</span><button class="icon-btn" data-act="order.move" data-i="${i}" data-by="-1" aria-label="Move ${agentName(d)} up" ${raw(i ? '' : 'disabled')}>${icon('send', 14)}</button><button class="icon-btn flip" data-act="order.move" data-i="${i}" data-by="1" aria-label="Move ${agentName(d)} down" ${raw(i < all.length - 1 ? '' : 'disabled')}>${icon('send', 14)}</button><button class="icon-btn" data-act="order.drop" data-i="${i}" aria-label="Remove ${agentName(d)}">${icon('close', 14)}</button></li>`)}</ol>
      ${select('order.add', '', [['', 'Add an agent'], ...Object.entries(AGENTS).filter(([k]) => !['auto', 'mock', ...(p.auto_fallback_order || [])].includes(k)).map(([k, a]) => [k, a.name])], 'Add an agent to the order')}`;
  },

  usage: () => html`<h2>Usage</h2><p class="hint">Oxide asks Claude Code and Codex what is left on your plan and keeps it up to date. Gemini does not say, so only its reset time is known; enter a number if you want to track it.</p>
    ${S.quotas.filter(q => q.connected && q.driver !== 'mock' && (q.windows?.length || q.usd_spent_today)).map(q => html`<section class="usage-card"><header><h3>${agentName(q.driver)}</h3>${q.plan ? html`<span class="tag">${q.plan}</span>` : ''}</header>
      ${(q.windows || []).map(w => html`<div class="limit"><span>${{ '5h': '5 hours', weekly: 'Week', daily: 'Day' }[w.label] || w.label}</span>${meter(w)}<b class="num">${w.percent_remaining == null ? 'unknown' : Math.round(w.percent_remaining) + '% left'}</b><small>${w.resets_at ? 'resets in ' + countdown(w.resets_at) : ''}</small></div>`)}
      <div class="row usage-edit">${(q.windows || []).some(w => w.source !== 'live') ? html`<label>5-hour % left <input type="number" min="0" max="100" data-q="${q.provider}" data-f="five_hour_percent_remaining" value="${q.five_hour_percent_remaining ?? ''}"></label><label>Week % left <input type="number" min="0" max="100" data-q="${q.provider}" data-f="weekly_percent_remaining" value="${q.weekly_percent_remaining ?? ''}"></label>` : ''}
        ${AGENTS[q.driver]?.kind === 'api' ? html`<label>Monthly budget in USD <input type="number" min="0" data-q="${q.provider}" data-f="usd_monthly_budget" value="${q.usd_monthly_budget ?? ''}"></label><span class="hint">${'$' + (q.usd_spent_today || 0).toFixed(2)} spent today</span>` : ''}</div></section>`)}
    <button class="btn" data-act="usage.save">Save numbers</button>`,

  assistants: () => html`<h2>Assistants</h2><p class="hint">An assistant is a set of instructions with a preferred agent. Pick one when you start a chat.</p>
    <div class="row"><button class="btn primary" data-act="assistant.edit" data-id="">${icon('plus')}New assistant</button></div>
    <ul class="rows">${S.assistants.map(a => html`<li>${avatar(a.avatar, 36)}<div><strong>${a.name}</strong><small>${a.specialty}</small></div><button class="btn sm" data-act="assistant.edit" data-id="${a.id}">Edit</button></li>`)}</ul>
    <h3>Making Office files</h3><p class="hint">Document assistants write Word, PowerPoint, Excel and PDF files with Python. LibreOffice shows them here.</p>
    ${X.caps ? html`<ul class="checklist">${[['Python', X.caps.python, X.caps.python_version || 'Get it from python.org'], ['Word files (python-docx)', X.caps.python_libs?.docx], ['PowerPoint files (python-pptx)', X.caps.python_libs?.pptx], ['Excel files (openpyxl)', X.caps.python_libs?.openpyxl], ['PDF files (reportlab)', X.caps.python_libs?.reportlab], ['LibreOffice', X.caps.libreoffice, X.caps.libreoffice ? '' : 'Get it from libreoffice.org']].map(([n, ok, note]) => html`<li class="${ok ? 'ok' : ''}">${icon(ok ? 'check' : 'close', 14)}<span>${n}</span><small>${note || (ok ? '' : 'Missing')}</small></li>`)}</ul>
      ${X.caps.python && Object.values(X.caps.python_libs || {}).some(v => !v) ? html`<button class="btn" data-act="text.term" data-text="python -m pip install --user python-docx python-pptx openpyxl reportlab">Install the missing Python parts</button>` : ''}` : html`<p class="hint">Checking…</p>`}`,

  look: () => {
    const themes = allThemes(), t = themes[prefs.theme] || THEMES.temper;
    return html`<h2>Appearance</h2>
      <div class="themes">${Object.entries(themes).map(([id, x]) => {
        const s = x.schemes[id === prefs.theme ? prefs.scheme[id] || 0 : 0] || x.schemes[0];
        return html`<button class="theme ${id === prefs.theme ? 'on' : ''}" data-act="theme.set" data-id="${id}" aria-pressed="${String(!!(id === prefs.theme))}"><span class="swatch" style="${Object.entries(s.v).map(([k, v]) => `${k}:${v}`).join(';')}"><i></i><i></i><i></i></span><strong>${x.name}</strong><small>${x.desc}</small></button>`;
      })}</div>
      ${row('Colours', html`<div class="dots">${t.schemes.map((s, i) => html`<button class="${i === (prefs.scheme[prefs.theme] || 0) ? 'on' : ''}" data-act="scheme.set" data-i="${i}" aria-pressed="${String(!!(i === (prefs.scheme[prefs.theme] || 0)))}"><i style="background:${s.dot}"></i>${s.name}</button>`)}</div>`)}
      ${row('Backdrop', select('look.set', prefs.backdrop, BACKDROPS, 'Backdrop', { key: 'backdrop' }), 'Shown behind the start screen.')}
      ${row('Let the backdrop move', toggle('look.motion', prefs.motion, 'Let the backdrop move'), 'Uses a little more power. Follows your reduced-motion setting.')}
      ${row('Interface size', select('look.set', prefs.uiSize, [['normal', 'Normal'], ['big', 'Large'], ['huge', 'Extra large']], 'Interface size', { key: 'uiSize' }))}
      ${row('Message text size', select('look.set', prefs.fontSize, [[13, 'Small'], [14, 'Medium'], [16, 'Large'], [18, 'Extra large']], 'Message text size', { key: 'fontSize' }))}
      <p class="hint">Add your own: put a .toml file in ${slashes(S.extensions?.root_dir || '~/.oxide')}/themes and restart Oxide.</p>`;
  },

  tools: () => html`<h2>Tools</h2>
    <h3>MCP servers</h3><p class="hint">Extra tools for every agent, such as GitHub or a database. Oxide starts them only when they are used.</p>
    <ul class="rows">${S.mcps.map(m => html`<li><div><strong>${m.name}</strong><small>${m.transport === 'http' ? m.endpoint : [m.endpoint, ...(m.args || [])].join(' ')}</small></div><button class="btn sm quiet" data-act="mcp.test" data-id="${m.id}">Test</button><button class="btn sm quiet" data-act="mcp.edit" data-id="${m.id}">Edit</button>${toggle('mcp.flip', m.enabled, m.name, { id: m.id })}</li>`)}</ul>
    ${S.mcps.length ? '' : html`<p class="empty">No servers yet.</p>`}
    <button class="btn" data-act="mcp.edit" data-id="">${icon('plus')}Add a server</button>
    <h3>What agents remember</h3><p class="hint">Short facts every agent gets in ${chatDir(current()) ? html`<b>${baseName(chatDir(current()))}</b>` : 'this folder'}. Agents add to this list too.</p>
    <ul class="rows">${S.memory.map(m => html`<li><div><strong>${m.key}</strong><small>${m.value}</small></div><small>${agentName(m.source_driver)}</small></li>`)}</ul>
    <div class="row"><input id="mem-k" placeholder="Name, such as style" aria-label="Name"><input id="mem-v" class="grow" placeholder="What to remember" aria-label="What to remember"><button class="btn" data-act="memory.add">Add</button></div>
    <h3>Your prompts and skills</h3><p class="hint">Markdown files in ${slashes(S.extensions?.root_dir || '~/.oxide')}/prompts become / commands.</p>
    <ul class="rows">${S.prompts.map(p => html`<li><div><strong>/${p.name}</strong><small>${p.description}</small></div><button class="btn sm quiet" data-act="folder.reveal" data-path="${p.path}">Show file</button></li>`)}${[...(S.extensions?.skills || []), ...(S.extensions?.agents || [])].map(x => html`<li><div><strong>${x.name}</strong><small>${x.description || ''}</small></div></li>`)}</ul>`,

  auto: () => html`<h2>Automations</h2><p class="hint">Prompts that run by themselves while Oxide is open or in the tray.</p>
    <ul class="rows">${S.schedules.map(s => html`<li><div><strong>${s.name}</strong><small>${s.schedule}, ${agentName(s.driver)}${s.running ? ', running now' : s.last_run_at ? `, last ran ${relTime(s.last_run_at)} ago` : ''}</small>${s.last_summary ? html`<small>${s.last_summary}</small>` : ''}</div>
      ${S.peer?.configured || S.peer?.role === 'server' ? html`<button class="btn sm quiet" data-act="auto.move" data-id="${s.id}" data-to="${(s.home || here()) === 'pc' ? 'server' : 'pc'}">Run on the ${(s.home || here()) === 'pc' ? 'server' : 'PC'}</button>` : ''}
      <button class="btn sm quiet" data-act="auto.run" data-id="${s.id}">Run now</button><button class="btn sm quiet" data-act="auto.edit" data-id="${s.id}">Edit</button>${toggle('auto.flip', s.enabled, s.name, { id: s.id })}</li>`)}</ul>
    ${S.schedules.length ? '' : html`<p class="empty">Nothing scheduled. Try a daily summary of what changed in a project.</p>`}
    <button class="btn primary" data-act="auto.edit" data-id="">${icon('plus')}New automation</button>`,

  pc: () => html`<h2>PC control</h2><p class="hint">Lets agents see your screen and use the mouse and keyboard. Each click and key asks you first, unless the chat is set to work on its own. Do not leave anything private open. Push the mouse into the top left corner, or use the button at the top of the window, to stop it at once.</p>
    ${row('Allow PC control', toggle('pc.arm', S.pc.armed, 'Allow PC control'), S.pc.armed ? 'On until you turn it off or close Oxide.' : 'Off.')}
    ${S.pc.armed ? html`${row('Only in this app', select('pc.lock', S.pc.lock || '', [['', 'Any app'], ...[...new Set((S.pc.windows || []).map(w => w.app))].map(a => [a, a])], 'Only in this app'), 'Agents cannot touch other windows.')}
      <button class="btn" data-act="pc.look">Take a test screenshot</button><div id="pc-shot"></div>` : ''}`,

  voice: () => {
    const v = S.voice || {}, st = S.voiceStatus || {};
    const stt = [['local_whisper', 'On this PC (Whisper)'], ['groq_cloud', 'Groq'], ['gemini_cloud', 'Gemini'], ['open_ai_cloud', 'OpenAI'], ['custom_open_ai_compatible', 'Another server']];
    const tts = [['os_native', 'Windows voice'], ['local_piper', 'On this PC (Piper)'], ['local_kokoro', 'On this PC (Kokoro)'], ['gemini_cloud', 'Gemini'], ['open_ai_cloud', 'OpenAI'], ['eleven_labs_cloud', 'ElevenLabs'], ['custom_open_ai_compatible', 'Another server']];
    return html`<h2>Voice</h2>
      ${row('Dictation', select('voice.set', v.stt_backend, stt, 'Dictation engine', { key: 'stt_backend' }), v.stt_backend === 'local_whisper' ? (st.whisper_binary && st.whisper_model_found ? 'Ready. Nothing leaves this PC.' : `Put whisper-cli and a ggml model in ${slashes(st.voice_dir || '~/.oxide/voice')}.`) : 'Your recording is sent to this service.')}
      ${field('v-stt-model', 'Dictation model', v.stt_model, 'data-change="voice.set" data-key="stt_model"')}
      ${v.stt_backend === 'custom_open_ai_compatible' ? field('v-stt-url', 'Dictation address', v.stt_endpoint, 'data-change="voice.set" data-key="stt_endpoint"') : ''}
      ${row('Reading aloud', select('voice.set', v.tts_backend, tts, 'Voice', { key: 'tts_backend' }), v.tts_backend === 'local_piper' && !(st.piper_binary && st.piper_model_found) ? `Put piper and a voice in ${slashes(st.voice_dir || '~/.oxide/voice')}.` : '')}
      ${field('v-voice', 'Voice name', v.tts_voice, 'data-change="voice.set" data-key="tts_voice"')}
      ${v.tts_backend === 'custom_open_ai_compatible' || v.tts_backend === 'local_kokoro' ? field('v-tts-url', 'Voice address', v.tts_endpoint, 'data-change="voice.set" data-key="tts_endpoint"') : ''}
      ${row('Say when a chat finishes', toggle('voice.speak', v.speak_status_updates, 'Say when a chat finishes'))}
      <button class="btn" data-act="voice.test">Try the voice</button>`;
  },

  devices: () => {
    const c = X.remote?.config, st = X.remote?.status, p = S.peer;
    return html`<h2>Phone and server</h2><p class="hint">Use your chats from your phone. The connection is encrypted, and each phone gets its own key that you can take back.</p>
      ${c ? html`${row('Reachable from', select('remote.set', c.mode, [['off', 'Nowhere'], ['lan', 'This Wi-Fi'], ['tailscale', 'Anywhere, through Tailscale']], 'Reachable from', { key: 'mode' }), st.error || st.note || (st.running ? st.urls.join(', ') : 'Off.'))}
        ${c.mode !== 'off' ? html`<div class="form">${field('r-port', 'Port', c.port, 'type="number" data-change="remote.set" data-key="port"')}${field('r-topic', 'Push topic (ntfy)', c.ntfy_topic, 'data-change="remote.set" data-key="ntfy_topic"', 'Optional. Sends only “a chat needs you”, never what it says.')}${field('r-ntfy', 'Push server', c.ntfy_server, 'data-change="remote.set" data-key="ntfy_server"')}</div>` : ''}
        ${st.running ? html`<div class="row"><button class="btn primary" data-act="pair" data-scope="full">Add a phone</button><button class="btn" data-act="pair" data-scope="chat">Add one that can only chat</button></div>` : ''}` : html`<p class="hint">Loading…</p>`}
      ${X.pair ? html`<div class="pair"><div class="qr">${raw(X.pair.qr_svg)}</div><div><p>Scan this with the phone's camera, or enter the code:</p><p class="code-big">${X.pair.code}</p><p class="hint">It works once and runs out soon.</p></div></div>` : ''}
      <ul class="rows">${X.devices.map(d => html`<li><div><strong>${d.name}</strong><small>${d.scope === 'full' ? 'Full access' : 'Chat only'}, ${d.last_seen ? `seen ${relTime(d.last_seen)} ago` : 'never seen'}</small></div><button class="btn sm danger" data-act="device.drop" data-id="${d.id}">Remove</button></li>`)}</ul>
      ${p && p.role !== 'server' ? html`<h3>Always-on server</h3><p class="hint">Run Oxide on a server too and your chats stay in step. Move one there and it goes on while this PC is off.</p>
        ${p.configured ? html`${row(p.connected ? 'Connected' : 'Not connected', html`<button class="btn danger" data-act="peer.unlink">Disconnect</button>`, p.error || p.server_url)}` : html`<div class="form">${field('p-url', 'Server address', '', 'placeholder="https://my-server:4100"')}${field('p-code', 'Pairing code', '')}${field('p-fp', 'Certificate fingerprint', '', '', 'Printed by oxide-daemon on the server.')}</div><button class="btn" data-act="peer.link">Connect</button>`}` : ''}`;
  },

  about: () => html`<h2>About</h2><div class="about"><span class="brand-big"></span><div><p><strong>Oxide ${S.version}</strong></p><p class="hint">One home for the coding agents you already pay for. Everything stays on this PC unless you connect a phone or server.</p></div></div>
    <h3>Keyboard</h3><dl class="keys">${[['Ctrl N', 'New chat'], ['Ctrl K', 'Find anything'], ['Ctrl F', 'Search chats'], ['Ctrl B', 'Show or hide the chat list'], ['Ctrl J', 'Show or hide the side panel'], ['Ctrl ,', 'Settings'], ['Esc', 'Stop the agent, or close what is open'], ['Y, A, N', 'Allow once, allow for this chat, deny'], ['/', 'Commands']].map(([k, t]) => html`<dt>${k.split(' ').map(x => html`<kbd>${x}</kbd>`)}</dt><dd>${t}</dd>`)}</dl>
    ${row('Your data', html`<button class="btn" data-act="folder.reveal" data-path="${S.extensions?.root_dir || ''}">Show in folder</button>`, slashes(S.extensions?.root_dir || ''))}
    ${row('Offline test agent', toggle('pref.flip', prefs.simulator, 'Offline test agent', { key: 'simulator' }), 'Adds “Simulator”, which answers without any account. For trying Oxide out.')}`,
};

/* ---------- Loading ---------- */
const later = p => p.then(() => redraw('settings')).catch(e => toast(e.message, 'error'));
const LOAD = {
  general: () => later(api('/settings/autostart').then(r => { S.autostart = r; })),
  agents: () => later(Promise.all([api('/providers').then(r => { S.providers = r; }), api('/quotas').then(r => { S.quotas = r; })])),
  usage: () => later(api('/quotas').then(r => { S.quotas = r; })),
  assistants: () => later(api('/preview/capabilities').then(r => { X.caps = r; })),
  tools: () => later(Promise.all([api('/mcps').then(r => { S.mcps = r; }), api('/memory?repo_path=' + encodeURIComponent(chatDir(current()))).then(r => { S.memory = r; })])),
  auto: () => later(api('/schedules').then(r => { S.schedules = r; })),
  pc: () => later(loadPc()),
  voice: () => later(Promise.all([api('/voice').then(r => { S.voice = r; }), api('/voice/status').then(r => { S.voiceStatus = r; })])),
  devices: () => later(Promise.all([api('/remote').then(r => { X.remote = r; }), api('/devices').then(r => { X.devices = r; }), api('/peer/status').then(r => { S.peer = r; })])),
};
export async function loadPc() {
  const r = await api('/pc-control');
  S.pc = { armed: r.armed, lock: r.locked_app || null, windows: r.armed ? await api('/pc-control/windows').catch(() => []) : [] };
  redraw('header');
}

view('settings', () => {
  if (S.view !== 'settings') return;
  const host = $('#settings-view'), page = $('#set-page');
  if (!page) {
    put(host, html`<nav aria-label="Settings">${PAGES.map(([id, label, ic]) => html`<button data-act="settings.open" data-tab="${id}">${icon(ic)}${label}</button>`)}</nav><div class="set-scroll"><div id="set-page"></div></div>`);
  }
  $$('nav button', host).forEach(b => (b.dataset.tab === S.settingsTab ? b.setAttribute('aria-current', 'page') : b.removeAttribute('aria-current')));
  const el = $('#set-page');
  // Redraw around the field being typed in, rather than over it.
  const f = document.activeElement;
  if (el.contains(f) && /^(INPUT|TEXTAREA|SELECT)$/.test(f.tagName) && el.dataset.tab === S.settingsTab && f.id) {
    f.addEventListener('blur', () => setTimeout(() => redraw('settings'), 150), { once: true });
    return;
  }
  el.dataset.tab = S.settingsTab;
  put(el, DRAW[S.settingsTab]());
});

const saveVoice = async patch => { S.voice = { ...S.voice, ...patch }; await api('/voice', { method: 'PUT', body: S.voice }); S.voiceStatus = await api('/voice/status'); redraw('settings'); };
const saveOrder = async list => { S.providers.auto_fallback_order = list; await api('/providers', { method: 'PUT', body: S.providers }); redraw('settings'); };
export async function speak(text) {
  const blob = await api('/voice/tts', { body: { text, voice: S.voice?.tts_voice || 'default' } });
  if (!(blob instanceof Blob) || !blob.size) return;
  const a = new Audio(URL.createObjectURL(blob));
  a.onended = () => URL.revokeObjectURL(a.src);
  await a.play();
}

on({
  'settings.open': d => {
    $$('dialog[open]').forEach(x => x.close());
    const same = S.view === 'settings' && S.settingsTab === d.tab;
    S.view = 'settings'; S.settingsTab = DRAW[d.tab] ? d.tab : 'general';
    if (!same) { redraw(); LOAD[S.settingsTab]?.(); $('.set-scroll')?.scrollTo(0, 0); }
  },
  'settings.close': () => { S.view = 'chat'; redraw(); },
  'pref.flip': d => { setPref({ [d.key]: !prefs[d.key] }); if (S.draft && d.key === 'isolate') S.draft.isolate = prefs.isolate; redraw('settings', 'composer'); },
  'pref.set': (d, el) => { setPref({ [d.key]: el.value }); if (S.draft) { if (d.key === 'agent') Object.assign(S.draft, { driver: el.value, model: prefs.model[el.value] || null }); if (d.key === 'permission') S.draft.autonomy = el.value; } redraw('settings', 'composer'); },
  'autostart.flip': async () => { S.autostart = await api('/settings/autostart', { method: 'PUT', body: { enabled: !S.autostart.enabled } }); redraw('settings'); },
  'look.set': (d, el) => { setPref({ [d.key]: d.key === 'fontSize' ? Number(el.value) : el.value }); applyLook(); },
  'look.motion': () => { setPref({ motion: !prefs.motion }); applyLook(); redraw('settings'); },
  'theme.set': d => { setPref({ theme: d.id }); applyLook(); redraw('settings'); },
  'scheme.set': d => { setPref({ scheme: { ...prefs.scheme, [prefs.theme]: Number(d.i) } }); applyLook(); redraw('settings'); },

  'providers.save': async () => {
    const next = { ...S.providers };
    ['groq_api_key', 'groq_model', 'openai_api_key', 'openai_base_url', 'openai_model', 'gemini_api_key', 'gemini_model', 'codex_model', 'claude_model', 'local_base_url', 'local_model'].forEach(k => { next[k] = $('#' + k).value.trim(); });
    await api('/providers', { method: 'PUT', body: next });
    document.activeElement?.blur?.();
    toast('Saved');
    [S.providers, S.quotas, S.models] = await Promise.all([api('/providers'), api('/quotas'), api('/models').catch(() => S.models)]);
    redraw();
  },
  'order.move': d => { const l = [...S.providers.auto_fallback_order], i = Number(d.i), j = i + Number(d.by); [l[i], l[j]] = [l[j], l[i]]; return saveOrder(l); },
  'order.drop': d => saveOrder(S.providers.auto_fallback_order.filter((_, i) => i !== Number(d.i))),
  'order.add': (d, el) => el.value && saveOrder([...(S.providers.auto_fallback_order || []), el.value]),
  'usage.save': async () => {
    const by = {};
    $$('[data-q]').forEach(i => { (by[i.dataset.q] ||= { provider: i.dataset.q })[i.dataset.f] = i.value === '' ? null : Number(i.value); });
    const full = Object.values(by).map(x => { const q = S.quotas.find(y => y.provider === x.provider) || {}; return { five_hour_percent_remaining: q.five_hour_percent_remaining ?? null, weekly_percent_remaining: q.weekly_percent_remaining ?? null, usd_monthly_budget: q.usd_monthly_budget ?? null, ...x }; });
    await api('/quotas', { method: 'PUT', body: full });
    S.quotas = await api('/quotas');
    toast('Saved'); redraw('settings', 'sidebar');
  },

  'mcp.flip': async d => { S.mcps = await api(`/mcps/${d.id}/toggle`, { method: 'POST' }); redraw('settings'); },
  'mcp.test': async (d, el) => { el.disabled = true; try { const r = await api(`/mcps/${d.id}/probe`, { method: 'POST' }); toast(`Works. It offers ${plural(r.count, 'tool')}`); } finally { el.disabled = false; } },
  'mcp.edit': d => {
    const m = S.mcps.find(x => x.id === d.id) || { id: '', name: '', transport: 'stdio', endpoint: '', args: [], enabled: true, description: '', tool_count: 0 };
    const quote = a => (/\s/.test(a) ? `"${a}"` : a);
    const box = dialog({
      title: m.id ? 'Edit server' : 'Add a server',
      body: html`${field('mcp-name', 'Name', m.name, 'autofocus')}${field('mcp-cmd', 'Command or address', m.transport === 'http' ? m.endpoint : [m.endpoint, ...(m.args || [])].map(quote).join(' '), 'placeholder="npx -y @modelcontextprotocol/server-github"', 'A command to run, or an address that starts with http.')}${field('mcp-about', 'What it is for', m.description)}`,
      foot: html`<button type="button" class="btn" data-close>Cancel</button><button type="submit" class="btn primary">Save</button>`,
    });
    box.addEventListener('submit', async () => {
      const name = $('#mcp-name', box).value.trim(), cmd = $('#mcp-cmd', box).value.trim();
      if (!name || !cmd) return;
      const web = /^https?:\/\//.test(cmd), parts = (cmd.match(/"[^"]*"|\S+/g) || []).map(x => x.replace(/^"|"$/g, ''));
      try {
        S.mcps = await api('/mcps', { body: { ...m, id: m.id || name.toLowerCase().replace(/[^a-z0-9]+/g, '-'), name, transport: web ? 'http' : 'stdio', endpoint: web ? cmd : parts[0], args: web ? [] : parts.slice(1), description: $('#mcp-about', box).value.trim() } });
        box.close(); redraw('settings');
      } catch (e) { toast(e.message, 'error'); }
    });
  },
  'memory.add': async () => {
    const key = $('#mem-k').value.trim(), value = $('#mem-v').value.trim(), repo_path = chatDir(current());
    if (!key || !value) return;
    await api('/memory', { body: { repo_path, key, value, source_driver: current().driver } });
    S.memory = await api('/memory?repo_path=' + encodeURIComponent(repo_path));
    document.activeElement?.blur?.(); $('#mem-k').value = ''; $('#mem-v').value = '';
    redraw('settings');
  },

  'auto.flip': async d => { const s = S.schedules.find(x => x.id === d.id); await api('/schedules', { body: { ...s, enabled: !s.enabled } }); await LOAD.auto(); },
  'auto.run': async d => { toast('Started'); await api(`/schedules/${d.id}/run`, { method: 'POST' }); await LOAD.auto(); },
  'auto.move': async d => { await api(`/schedules/${d.id}/home`, { body: { to: d.to } }); await LOAD.auto(); },
  'auto.edit': d => {
    const s = S.schedules.find(x => x.id === d.id) || { id: '00000000-0000-0000-0000-000000000000', name: '', schedule: 'daily 09:00', prompt: '', repo_path: chatDir(current()), driver: prefs.agent, enabled: true, tz: Intl.DateTimeFormat().resolvedOptions().timeZone };
    const box = dialog({
      title: d.id ? 'Edit automation' : 'New automation',
      body: html`${field('au-name', 'Name', s.name, 'autofocus required')}<label class="field"><span>What to do</span><textarea id="au-prompt" rows="4" required>${s.prompt}</textarea></label>
        ${field('au-when', 'When', s.schedule, 'list="au-list" required', 'Such as “daily 09:00”, “every 6h”, or a cron line like “0 9 * * 1”.')}<datalist id="au-list">${['daily 09:00', 'every 30m', 'every 6h', '0 9 * * 1', '0 18 * * 1-5'].map(x => html`<option value="${x}"></option>`)}</datalist>
        ${field('au-dir', 'Folder', cleanPath(s.repo_path), 'required')}<label class="field"><span>Agent</span><select id="au-agent">${agentOptions().map(([k, l]) => html`<option value="${k}" ${raw(k === s.driver ? 'selected' : '')}>${l}</option>`)}</select></label>`,
      foot: html`${d.id ? html`<button type="button" class="btn danger" id="au-del">Delete</button><span class="grow"></span>` : ''}<button type="button" class="btn" data-close>Cancel</button><button type="submit" class="btn primary">Save</button>`,
    });
    $('#au-del', box)?.addEventListener('click', async () => { box.close(); if (await confirmBox({ title: 'Delete this automation?', text: `“${s.name}” will not run again.`, ok: 'Delete', danger: true })) { await api(`/schedules/${s.id}`, { method: 'DELETE' }); await LOAD.auto(); } });
    box.addEventListener('submit', async () => {
      try {
        await api('/schedules', { body: { ...s, name: $('#au-name', box).value.trim(), prompt: $('#au-prompt', box).value.trim(), schedule: $('#au-when', box).value.trim(), repo_path: $('#au-dir', box).value.trim(), driver: $('#au-agent', box).value } });
        box.close(); await LOAD.auto();
      } catch (e) { toast(e.message, 'error'); }
    });
  },

  'pc.arm': async () => {
    if (!S.pc.armed && !await confirmBox({ title: 'Allow PC control?', text: 'Agents can then take screenshots and use your mouse and keyboard. Unless a chat has full access, each action asks you first.', ok: 'Allow' })) return;
    await api('/pc-control/arm', { body: { armed: !S.pc.armed } });
    await loadPc(); redraw('settings');
  },
  'pc.halt': async () => { await api('/pc-control/halt', { method: 'POST' }); await loadPc(); toast('PC control stopped'); redraw('settings'); },
  'pc.lock': async (d, el) => { await api('/pc-control/lock', { body: { app: el.value || null } }); await loadPc(); redraw('settings'); },
  'pc.look': async () => { const r = await api('/pc-control/screen'); put($('#pc-shot'), html`<img alt="What agents see" src="data:image/jpeg;base64,${r.jpeg_b64}">`); },

  'voice.set': (d, el) => saveVoice({ [d.key]: el.value.trim() || null }),
  'voice.speak': () => saveVoice({ speak_status_updates: !S.voice.speak_status_updates }),
  'voice.test': () => speak('Oxide will sound like this.'),

  'remote.set': async (d, el) => {
    const config = { ...X.remote.config, [d.key]: d.key === 'port' ? Number(el.value) : el.value.trim() };
    X.remote = await api('/remote', { method: 'PUT', body: config }); X.pair = null;
    redraw('settings');
    setTimeout(() => S.settingsTab === 'devices' && LOAD.devices(), 1500);
  },
  pair: async d => { X.pair = await api('/devices/pair', { body: { scope: d.scope } }); redraw('settings'); },
  'device.drop': async d => { await api(`/devices/${d.id}`, { method: 'DELETE' }); await LOAD.devices(); toast('Removed. That phone can no longer connect'); },
  'peer.link': async () => { await api('/peer/link', { method: 'PUT', body: { url: $('#p-url').value.trim(), code: $('#p-code').value.trim(), fingerprint: $('#p-fp').value.trim() } }); toast('Connected'); await LOAD.devices(); redraw(); },
  'peer.unlink': async () => { if (!await confirmBox({ title: 'Disconnect the server?', text: 'Chats stay on both machines but stop syncing.', ok: 'Disconnect', danger: true })) return; await api('/peer/link', { method: 'DELETE' }); await LOAD.devices(); redraw(); },

  'assistant.edit': d => editAssistant(S.assistants.find(a => a.id === d.id)),
  'assistant.fromChat': d => {
    const c = chatById(d.id), first = c.timeline.find(e => e.type === 'user_prompt')?.text || '';
    editAssistant({ id: '', name: '', driver: c.driver, model: c.model, specialty: '', tagline: '', avatar: 'spark', starters: [first.slice(0, 120)].filter(Boolean), system_prompt: S.assistants.find(a => a.id === S.links[c.id])?.system_prompt || '' });
  },
});

export async function loadAssistants() {
  const r = await api('/assistants');
  S.assistants = r.assistants || []; S.links = r.links || {}; S.signIn = r.sign_in || {};
}
function editAssistant(a) {
  const x = a || { id: '', name: '', driver: 'auto', model: 'default', specialty: '', tagline: '', avatar: 'spark', starters: [], system_prompt: '' };
  let face = x.avatar;
  const box = dialog({
    title: x.id ? 'Edit assistant' : 'New assistant',
    body: html`<div class="faces" role="radiogroup" aria-label="Picture">${AVATARS.map(i => html`<button type="button" role="radio" aria-checked="${String(!!(i === face))}" aria-label="${i}" data-face="${i}">${avatar(i, 34)}</button>`)}</div>
      ${field('as-name', 'Name', x.name, 'required autofocus')}${field('as-what', 'What it is good at', x.specialty)}${field('as-tag', 'Tagline', x.tagline)}
      <label class="field"><span>Instructions</span><textarea id="as-sys" rows="7" placeholder="How it should work, what it should avoid, how answers should look">${x.system_prompt}</textarea></label>
      <label class="field"><span>Suggestions, one per line</span><textarea id="as-start" rows="3">${(x.starters || []).join('\n')}</textarea></label>
      <label class="field"><span>Preferred agent</span><select id="as-agent">${agentOptions().map(([k, l]) => html`<option value="${k}" ${raw(k === x.driver ? 'selected' : '')}>${l}</option>`)}</select></label>`,
    foot: html`${x.id && !x.builtin ? html`<button type="button" class="btn danger" id="as-del">Delete</button><span class="grow"></span>` : ''}<button type="button" class="btn" data-close>Cancel</button><button type="submit" class="btn primary">Save</button>`,
  });
  $('.faces', box).addEventListener('click', ev => { const b = ev.target.closest('[data-face]'); if (!b) return; face = b.dataset.face; $$('[data-face]', box).forEach(y => y.setAttribute('aria-checked', String(y === b))); });
  $('#as-del', box)?.addEventListener('click', async () => {
    box.close();
    if (!await confirmBox({ title: 'Delete this assistant?', text: `${x.name} is removed. Chats that used it stay.`, ok: 'Delete', danger: true })) return;
    await api(`/assistants/${x.id}`, { method: 'DELETE' }); await loadAssistants(); redraw();
  });
  box.addEventListener('submit', async () => {
    try {
      await api('/assistants', { body: { ...x, name: $('#as-name', box).value.trim(), specialty: $('#as-what', box).value.trim(), tagline: $('#as-tag', box).value.trim(), system_prompt: $('#as-sys', box).value.trim(), starters: $('#as-start', box).value.split('\n').map(s => s.trim()).filter(Boolean), driver: $('#as-agent', box).value, model: $('#as-agent', box).value === x.driver ? x.model : 'default', avatar: face } });
      box.close(); await loadAssistants(); toast('Saved'); redraw();
    } catch (e) { toast(e.message, 'error'); }
  });
}
