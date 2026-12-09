  /* ===== HOME SCREEN + ASSISTANTS =====
     An empty chat opens on a home screen: the agents found on this PC and a gallery of
     assistants (instructions + preferred agent). Links chat -> assistant live on this PC. */

  // Simple line icons (24×24, stroked with currentColor) so avatars follow every theme.
  const AVATARS = {
    finance: 'M3 17l6-6 4 4 8-8M14 7h7v7',
    coach: 'M12 20s-7-4.4-9.2-8.6A4.8 4.8 0 0112 6.2a4.8 4.8 0 019.2 5.2C19 15.6 12 20 12 20z',
    gamedev: 'M7 8h10a4 4 0 014 4v1a3.5 3.5 0 01-6.3 2.1L14 14h-4l-.7 1.1A3.5 3.5 0 013 13v-1a4 4 0 014-4zM7.5 10.5v3M6 12h3M16 11.5h.01M18 13.5h.01',
    social: 'M4 5h12v8H8l-4 3zM20 9v8l-3-2h-6',
    automation: 'M13 2L4 14h7l-1 8 9-12h-7z',
    diagrams: 'M4 4h6v5H4zM14 15h6v5h-6zM7 9v4h10v2',
    design3d: 'M12 2l9 5v10l-9 5-9-5V7zM12 12l9-5M12 12v10M12 12L3 7',
    data: 'M5 20V11M10 20V5M15 20v-7M20 20v-4M3 20h19',
    uiux: 'M3 4h18v16H3zM3 9h18M9 9v11',
    writer: 'M4 20l4-1 11-11-3-3L5 16zM14 6l3 3',
    research: 'M11 4a7 7 0 100 14 7 7 0 000-14zM21 21l-5-5',
    planner: 'M10 6h10M10 12h10M10 18h10M4 6l1 1 2-2M4 12l1 1 2-2M4 18l1 1 2-2',
    documents: 'M6 2h8l5 5v15H6zM14 2v5h5M9 13h7M9 17h7',
    slides: 'M3 4h18v12H3zM12 16v4M8 20h8M7 8h6M7 11h9',
    sheets: 'M3 4h18v16H3zM3 10h18M3 15h18M9 4v16M15 4v16',
    spark: 'M12 3l2 6 6 2-6 2-2 6-2-6-6-2 6-2z',
    robot: 'M6 8h12v10H6zM12 4v4M9 13h.01M15 13h.01M3 12v3M21 12v3',
    star: 'M12 3l2.7 5.6 6.1.9-4.4 4.3 1 6.1-5.4-2.9-5.4 2.9 1-6.1-4.4-4.3 6.1-.9z',
  };
  const AVATAR_IDS = Object.keys(AVATARS);

  function avatarSvg(a, size = 40) {
    const id = AVATARS[a?.avatar] ? a.avatar : 'spark';
    const tint = 14 + (AVATAR_IDS.indexOf(id) * 7) % 30;
    return `<span class="as-ava" style="width:${size}px; height:${size}px; background:color-mix(in srgb, var(--primary) ${tint}%, var(--card));">
      <svg viewBox="0 0 24 24" width="${Math.round(size * 0.55)}" height="${Math.round(size * 0.55)}" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${AVATARS[id]}"/></svg>
    </span>`;
  }

  const AS = { list: [], links: {}, signIn: {}, loaded: false };

  async function loadAssistants() {
    try {
      const r = await api('/api/assistants');
      AS.list = r.assistants || [];
      AS.links = r.links || {};
      AS.signIn = r.sign_in || {};
      AS.loaded = true;
    } catch (e) { console.warn('assistants', e); }
    renderTimeline();
    renderHeader();
    if (state.settingsOpen && state.settingsTab === 'assistants') renderSettings();
  }
  function assistantOf(sessionId) {
    const id = AS.links[sessionId];
    return id ? AS.list.find(a => a.id === id) || null : null;
  }
  function driverName(d) {
    const o = document.querySelector(`#driver-select option[value="${d}"]`);
    return (o && (o.dataset.simple || o.textContent)) || d;
  }

  /** Small chip for the chat header. */
  function assistantChip(s) {
    const a = s && assistantOf(s.id);
    return a ? `<span class="as-chip" title="${esc(a.specialty)}">${avatarSvg(a, 20)}<span>${esc(a.name)}</span></span>` : '';
  }

  async function ensureChat() {
    if (!activeSession()) await createNewSession();
    return activeSession();
  }

  /* ---------- Home screen ---------- */
  const AGENT_ORDER = ['claude_cli', 'codex_cli', 'gemini_cli', 'antigravity_cli', 'open_code_cli', 'groq_api', 'local_server', 'open_ai_compatible'];

  function agentCards(s) {
    const cur = s?.driver;
    const card = (driver, title, status, cls, extra = '') =>
      `<button class="ag-card ${cur === driver ? 'on' : ''}" onclick="pickAgent('${driver}', '${cls}')" title="${esc(status)}">
        <strong>${esc(title)}</strong><span class="ag-st ${cls}">${esc(status)}</span>${extra}
      </button>`;
    const out = [card('auto', 'Auto', 'Best available now', 'ok')];
    for (const d of AGENT_ORDER) {
      const q = (state.quotas || []).find(x => x.driver === d);
      if (!q) continue;
      const isApi = /_api$|local_server|open_ai/.test(d);
      let status, cls = 'ok';
      if (!q.connected) { status = isApi ? 'Needs a key' : 'Not installed'; cls = 'off'; }
      else if (AS.signIn[d] === false) { status = 'Sign in'; cls = 'warn'; }
      else {
        const pct = q.five_hour_percent_remaining ?? q.weekly_percent_remaining;
        status = typeof pct === 'number' ? `Ready · ${Math.round(pct)}% left` : (AS.signIn[d] ? 'Ready' : 'Installed');
      }
      out.push(card(d, driverName(d), status, cls));
    }
    return out.join('');
  }

  const SIGN_IN_CMD = { claude_cli: 'claude', codex_cli: 'codex login', gemini_cli: 'gemini' };
  async function pickAgent(driver, cls) {
    if (cls === 'off') {
      if (/_api$|local_server|open_ai/.test(driver)) { openSettings('api'); toast('Add the key or URL for ' + driverName(driver)); }
      else toast(`${driverName(driver)} isn't installed on this PC. Install its CLI, then reopen OXIDE.`);
      return;
    }
    if (cls === 'warn') {
      toast(`Sign in once: run "${SIGN_IN_CMD[driver] || driver}" in the terminal that just opened.`);
      setUiMode('pro'); setInspector('term'); try { await newTerminal(); } catch {}
      return;
    }
    const s = await ensureChat();
    if (s && s.driver !== driver) await switchDriver(driver);
  }

  function renderHome(s) {
    const a = s && assistantOf(s.id);
    if (a) {
      return `<div class="home anim-in">
        <div class="as-hero">
          ${avatarSvg(a, 64)}
          <div>
            <div class="as-hero-name">${esc(a.name)}</div>
            <div class="muted">${esc(a.specialty)}${a.driver && a.driver !== 'auto' ? ' · prefers ' + esc(driverName(a.driver)) : ''}</div>
            ${a.tagline ? `<div class="as-tag">“${esc(a.tagline)}”</div>` : ''}
          </div>
        </div>
        ${(a.starters || []).length ? `<div class="as-starters">${a.starters.map(t => `<button class="as-starter" onclick="useStarter(${jsArg(t)})">${esc(t)}</button>`).join('')}</div>` : ''}
        <button class="as-link" onclick="pickAssistant(null)">Choose a different assistant</button>
      </div>`;
    }
    const folder = cleanPath(s?.repo_path || state.activeWorkspacePath || state.fsDir || '.');
    const list = AS.list;
    return `<div class="home anim-in">
      <div class="home-title">What are we working on?</div>
      <div class="home-row muted">Start in <button class="as-link" onclick="pickProjectFolder()" title="Pick the folder this chat works in">${esc(folder === '.' ? 'choose a folder' : (folder.split(/[\\/]/).filter(Boolean).pop() || folder))} ▾</button></div>
      <div class="home-label">Agents</div>
      <div class="ag-row">${agentCards(s)}</div>
      <div class="home-label">Assistants <button class="as-link" onclick="openAssistantEditor()">+ New assistant</button></div>
      <div class="as-grid">
        ${list.map(x => `<button class="as-card" onclick="pickAssistant(${jsArg(x.id)})" title="${esc(x.tagline || x.specialty)}">
          ${DOC_ASSISTANTS.includes(x.id) && docsMissing() ? '<span class="as-warn" title="Needs Python libraries or LibreOffice: see Settings → Assistants">!</span>' : ''}
          ${avatarSvg(x, 44)}
          <strong>${esc(x.name)}</strong>
          <span class="muted">${esc(x.specialty || 'Assistant')}</span>
          ${x.tagline ? `<span class="as-tag">“${esc(x.tagline)}”</span>` : ''}
        </button>`).join('')}
        <button class="as-card as-new" onclick="openAssistantEditor()">${avatarSvg({ avatar: 'spark' }, 44)}<strong>New assistant</strong><span class="muted">Your own instructions</span></button>
      </div>
      ${AS.loaded ? '' : '<div class="muted" style="font-size:11px;">Loading assistants…</div>'}
    </div>`;
  }

  async function pickAssistant(id) {
    const s = await ensureChat();
    if (!s) return;
    try {
      await api(`/api/sessions/${s.id}/assistant`, { method: 'POST', body: JSON.stringify({ assistant_id: id }) });
    } catch (e) { toast('Could not set assistant: ' + e.message); return; }
    if (id) AS.links[s.id] = id; else delete AS.links[s.id];
    const a = id && AS.list.find(x => x.id === id);
    if (a && a.driver && a.driver !== 'auto' && a.driver !== s.driver) await switchDriver(a.driver);
    renderTimeline(); renderHeader();
    document.getElementById('prompt-input')?.focus();
  }
  function useStarter(text) {
    const input = document.getElementById('prompt-input');
    input.value = text; input.focus();
    input.setSelectionRange(text.length, text.length);
  }

  /* ---------- Editor ---------- */
  function slugify(name) {
    return (String(name).toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40) || 'assistant') + '-' + Math.random().toString(36).slice(2, 6);
  }
  function openAssistantEditor(id, mode) {
    const src = id ? AS.list.find(a => a.id === id) : null;
    const copy = mode === 'duplicate' || (src && src.builtin);
    const a = src ? { ...src } : { id: '', name: '', specialty: '', tagline: '', avatar: 'spark', driver: 'auto', model: 'default', starters: [], system_prompt: '' };
    if (mode === 'from-chat') Object.assign(a, FROM_CHAT);
    if (copy) { a.name = src.name + (mode === 'duplicate' ? ' (copy)' : ''); a.id = ''; }
    const isNew = !a.id;
    let ov = document.getElementById('as-overlay');
    if (!ov) {
      ov = document.createElement('div');
      ov.id = 'as-overlay'; ov.className = 'cmd-overlay mono';
      ov.onclick = e => { if (e.target === ov) closeAssistantEditor(); };
      document.getElementById('app').appendChild(ov);
    }
    const drivers = [...document.querySelectorAll('#driver-select option')].map(o => `<option value="${o.value}" ${o.value === a.driver ? 'selected' : ''}>${esc(o.dataset.simple || o.textContent)}</option>`).join('');
    ov.innerHTML = `<div class="cmd-modal surface as-editor" role="dialog" aria-label="Assistant">
      <div class="as-ed-head"><strong>${isNew ? 'New assistant' : 'Edit assistant'}</strong><button class="pill" onclick="closeAssistantEditor()">Esc</button></div>
      <div class="as-ed-body">
        <input type="hidden" id="as-id" value="${esc(a.id)}" />
        <div class="as-ed-ava">${AVATAR_IDS.map(k => `<button class="as-ava-pick ${k === a.avatar ? 'on' : ''}" data-ava="${k}" onclick="pickAvatar('${k}')" title="${k}">${avatarSvg({ avatar: k }, 30)}</button>`).join('')}</div>
        <label>Name <input id="as-name" value="${esc(a.name)}" placeholder="e.g. Rita" /></label>
        <label>Specialty <input id="as-spec" value="${esc(a.specialty)}" placeholder="e.g. Code reviewer" /></label>
        <label>One-line pitch <input id="as-tag" value="${esc(a.tagline)}" placeholder="What it's great at, in a few words" /></label>
        <div class="as-ed-row">
          <label>Agent <select id="as-driver">${drivers}</select></label>
          <label>Model <input id="as-model" value="${esc(a.model === 'default' ? '' : a.model)}" placeholder="default" /></label>
        </div>
        <label>Instructions <textarea id="as-prompt" rows="8" placeholder="Who it is, how it works, what it always or never does…">${esc(a.system_prompt)}</textarea></label>
        <label>Starter prompts (one per line) <textarea id="as-starters" rows="3">${esc((a.starters || []).join('\n'))}</textarea></label>
      </div>
      <div class="as-ed-foot">
        ${!isNew ? `<button class="pill pill-danger" onclick="deleteAssistant(${jsArg(a.id)})">Delete</button>` : '<span></span>'}
        <div class="row"><button class="pill" onclick="closeAssistantEditor()">Cancel</button><button class="pill pill-primary" onclick="saveAssistantForm()">Save</button></div>
      </div>
    </div>`;
    ov.dataset.ava = a.avatar || 'spark';
    ov.classList.add('open');
    setTimeout(() => document.getElementById('as-name')?.focus(), 30);
  }
  let FROM_CHAT = {};
  function saveChatAsAssistant() {
    const s = activeSession();
    if (!s) return;
    const first = (s.timeline || []).find(e => e.type === 'user_prompt');
    FROM_CHAT = {
      name: '', driver: s.driver, model: s.model || 'default', avatar: 'star',
      system_prompt: first ? `Drafted from this chat's first message — edit it into instructions:\n\n${first.text}` : '',
    };
    openAssistantEditor(null, 'from-chat');
  }
  function pickAvatar(k) {
    const ov = document.getElementById('as-overlay');
    ov.dataset.ava = k;
    ov.querySelectorAll('.as-ava-pick').forEach(b => b.classList.toggle('on', b.dataset.ava === k));
  }
  function closeAssistantEditor() { document.getElementById('as-overlay')?.classList.remove('open'); }
  async function saveAssistantForm() {
    const v = id => document.getElementById(id).value;
    const name = v('as-name').trim();
    if (!name) { toast('Give the assistant a name'); return; }
    const body = {
      id: v('as-id') || slugify(name), name,
      specialty: v('as-spec').trim(), tagline: v('as-tag').trim(),
      avatar: document.getElementById('as-overlay').dataset.ava || 'spark',
      driver: v('as-driver'), model: v('as-model').trim() || 'default',
      system_prompt: v('as-prompt'), starters: v('as-starters').split('\n').map(x => x.trim()).filter(Boolean),
      builtin: false,
    };
    try { await api('/api/assistants', { method: 'POST', body: JSON.stringify(body) }); }
    catch (e) { toast('Could not save: ' + e.message); return; }
    closeAssistantEditor();
    toast(`Saved “${name}” to ~/.oxide/agents`);
    await loadAssistants();
  }
  async function deleteAssistant(id) {
    const a = AS.list.find(x => x.id === id);
    if (!confirm(`Delete “${a?.name || id}”? Its file moves to ~/.oxide/agents/.deleted.`)) return;
    try { await api(`/api/assistants/${encodeURIComponent(id)}`, { method: 'DELETE' }); }
    catch (e) { toast('Could not delete: ' + e.message); return; }
    closeAssistantEditor();
    await loadAssistants();
  }

  /* ---------- Settings → Assistants ---------- */
  const DOC_ASSISTANTS = ['documents', 'slides', 'sheets'];
  function renderAssistantSettings() {
    if (!PV.caps) loadPreviewCaps().then(() => { if (state.settingsTab === 'assistants') renderSettings(); });
    return `<h3 style="margin-bottom:6px;">Assistants</h3>
      <div class="muted" style="font-size:11px; margin-bottom:12px;">Built-in assistants are read-only — duplicate one to change it. Yours are saved as files in <code>~/.oxide/agents</code>, so you can back them up or share them.</div>
      <div class="row" style="margin-bottom:12px;"><button class="pill pill-primary" onclick="openAssistantEditor()">+ New assistant</button></div>
      ${renderDocsSetup()}
      <div class="as-list">
        ${AS.list.map(a => `<div class="as-item">
          ${avatarSvg(a, 34)}
          <div style="flex:1; min-width:0;"><strong>${esc(a.name)}</strong> <span class="muted">· ${esc(a.specialty || '')}</span>${a.builtin ? ' <span class="badge">Built-in</span>' : ''}
            <div class="muted" style="font-size:11px; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">${esc(a.tagline || a.system_prompt.slice(0, 120))}</div></div>
          ${a.builtin ? '' : `<button class="act" onclick="openAssistantEditor(${jsArg(a.id)})">Edit</button>`}
          <button class="act" onclick="openAssistantEditor(${jsArg(a.id)}, 'duplicate')">Duplicate</button>
        </div>`).join('')}
      </div>`;
  }

  addEventListener('keydown', e => { if (e.key === 'Escape') closeAssistantEditor(); });
  setTimeout(loadAssistants, 0);
  setTimeout(() => loadPreviewCaps().then(() => { const s = activeSession(); if (s && !s.timeline?.length) renderTimeline(); }), 1500);
