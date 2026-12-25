  const API = '';
  const THEMES = {
    carbon: {
      name: 'CARBON', desc: 'Stealth obsidian with precision dot matrix',
      schemes: [
        { name: 'Acid Lime', dot: '#c8ff00', v: { '--bg':'#09090b','--content':'#0c0c0f','--sidebar':'#09090b','--card':'#121216','--border':'#242429','--fg':'#f4f4f5','--muted':'#7e7e8a','--primary':'#c8ff00','--primary-fg':'#09090b' } },
        { name: 'Ice Cyan',  dot: '#38bdf8', v: { '--bg':'#080b10','--content':'#0b1017','--sidebar':'#080b10','--card':'#111824','--border':'#213044','--fg':'#f0f6fc','--muted':'#7c8fa6','--primary':'#38bdf8','--primary-fg':'#04121c' } },
        { name: 'Crimson',   dot: '#ff3355', v: { '--bg':'#0b0809','--content':'#100b0d','--sidebar':'#0b0809','--card':'#171013','--border':'#332026','--fg':'#f7eff1','--muted':'#997a82','--primary':'#ff3355','--primary-fg':'#ffffff' } }
      ]
    },
    dither: {
      name: '1-BIT DITHER', desc: 'Monochrome Playdate / Mac with live Bayer dither',
      schemes: [
        { name: 'Cream Ink', dot: '#f4f1e6', v: { '--bg':'#f4f1e6','--content':'#f4f1e6','--sidebar':'#f4f1e6','--card':'#f4f1e6','--border':'#111111','--fg':'#111111','--muted':'#4a4840','--primary':'#111111','--primary-fg':'#f4f1e6' } },
        { name: 'Inverse',   dot: '#111111', v: { '--bg':'#0d0d0d','--content':'#0d0d0d','--sidebar':'#0d0d0d','--card':'#151515','--border':'#f2f0e8','--fg':'#f2f0e8','--muted':'#a6a39a','--primary':'#f2f0e8','--primary-fg':'#0d0d0d' } },
        { name: 'DMG Olive', dot: '#cad4a5', v: { '--bg':'#cad4a5','--content':'#cad4a5','--sidebar':'#c0ca9b','--card':'#d2dcb0','--border':'#182410','--fg':'#182410','--muted':'#3d4f2e','--primary':'#182410','--primary-fg':'#cad4a5' } }
      ]
    },
    ascii: {
      name: 'ASCII // TUI', desc: 'Dashed terminal brutalism & drifting ASCII glyphs',
      schemes: [
        { name: 'Amber',    dot: '#ffb000', v: { '--bg':'#060606','--content':'#060606','--sidebar':'#060606','--card':'#0c0c0c','--border':'#3a3528','--fg':'#e5dcc5','--muted':'#8a7f68','--primary':'#ffb000','--primary-fg':'#060606' } },
        { name: 'VT100',    dot: '#4ade80', v: { '--bg':'#050806','--content':'#050806','--sidebar':'#050806','--card':'#0a100c','--border':'#1e3a29','--fg':'#d1fae5','--muted':'#6b9e80','--primary':'#4ade80','--primary-fg':'#050806' } },
        { name: 'Monolith', dot: '#e5e5e5', v: { '--bg':'#060606','--content':'#060606','--sidebar':'#060606','--card':'#0e0e0e','--border':'#363636','--fg':'#e5e5e5','--muted':'#888888','--primary':'#e5e5e5','--primary-fg':'#060606' } }
      ]
    },
    swiss_dark: {
      name: 'DARK SWISS', desc: 'Matte industrial charcoal + Braun/TE precision accents',
      schemes: [
        { name: 'Signal Orange', dot: '#ff4f00', v: { '--bg':'#141413','--content':'#181816','--sidebar':'#121211','--card':'#1e1d1b','--border':'#302e2a','--fg':'#f2f0ea','--muted':'#8e8a80','--primary':'#ff4f00','--primary-fg':'#ffffff' } },
        { name: 'Klein Blue',    dot: '#3b82f6', v: { '--bg':'#121418','--content':'#16191f','--sidebar':'#101216','--card':'#1c2028','--border':'#2d3340','--fg':'#eff2f7','--muted':'#848d9e','--primary':'#3b82f6','--primary-fg':'#ffffff' } },
        { name: 'Braun Olive',   dot: '#84cc16', v: { '--bg':'#141512','--content':'#181915','--sidebar':'#121310','--card':'#1f201b','--border':'#31332a','--fg':'#f1f2ec','--muted':'#8b8e80','--primary':'#84cc16','--primary-fg':'#111408' } }
      ]
    },
    swiss: {
      name: 'SWISS LIGHT', desc: 'Industrial matte paper + registration ticks',
      schemes: [
        { name: 'Signal Orange', dot: '#ff4f00', v: { '--bg':'#f1f0eb','--content':'#f7f6f2','--sidebar':'#e9e7e0','--card':'#ffffff','--border':'#cbc8be','--fg':'#141413','--muted':'#68655e','--primary':'#ff4f00','--primary-fg':'#ffffff' } },
        { name: 'Klein Blue',    dot: '#0047ff', v: { '--bg':'#f0f2f5','--content':'#f7f8fa','--sidebar':'#e6e9ef','--card':'#ffffff','--border':'#c5ccd8','--fg':'#10131a','--muted':'#5c6578','--primary':'#0047ff','--primary-fg':'#ffffff' } },
        { name: 'Braun Olive',   dot: '#4d7c0f', v: { '--bg':'#f1f1ec','--content':'#f8f8f3','--sidebar':'#e7e7df','--card':'#ffffff','--border':'#c7c7ba','--fg':'#161712','--muted':'#666859','--primary':'#4d7c0f','--primary-fg':'#ffffff' } }
      ]
    },
    crt: {
      name: 'PHOSPHOR CRT', desc: 'Cathode scanlines + live thinking oscilloscope',
      schemes: [
        { name: 'P1 Green', dot: '#33ff66', v: { '--bg':'#050a06','--content':'#070d08','--sidebar':'#050a06','--card':'#0a140c','--border':'#183a20','--fg':'#b8f7c4','--muted':'#4c8c59','--primary':'#33ff66','--primary-fg':'#031206' } },
        { name: 'P3 Amber', dot: '#ffb000', v: { '--bg':'#0a0702','--content':'#0f0b04','--sidebar':'#0a0702','--card':'#140f05','--border':'#3d2c0d','--fg':'#ffe2a8','--muted':'#996f24','--primary':'#ffb000','--primary-fg':'#0a0702' } },
        { name: 'P4 Cyan',  dot: '#5eead4', v: { '--bg':'#040a0a','--content':'#060f0f','--sidebar':'#040a0a','--card':'#091616','--border':'#153a36','--fg':'#ccfbf1','--muted':'#458a80','--primary':'#5eead4','--primary-fg':'#040a0a' } }
      ]
    },
    blueprint: {
      name: 'BLUEPRINT', desc: 'CAD drafting table + live cursor crosshairs',
      schemes: [
        { name: 'Cyan CAD',   dot: '#5ce1e6', v: { '--bg':'#0b192c','--content':'#0d1f36','--sidebar':'#091526','--card':'#112642','--border':'#254873','--fg':'#e6f2ff','--muted':'#7ba3cf','--primary':'#5ce1e6','--primary-fg':'#071324' } },
        { name: 'Arch White', dot: '#ffffff', v: { '--bg':'#0d1f3a','--content':'#102546','--sidebar':'#09172d','--card':'#132b4f','--border':'#2b5182','--fg':'#ffffff','--muted':'#8cb1de','--primary':'#ffffff','--primary-fg':'#0b192c' } },
        { name: 'Draft Gold', dot: '#fbbf24', v: { '--bg':'#0c1829','--content':'#0f1e33','--sidebar':'#091220','--card':'#12233b','--border':'#25436b','--fg':'#f1f5f9','--muted':'#7a96ba','--primary':'#fbbf24','--primary-fg':'#0c1829' } }
      ]
    }
  };

  const BACKDROP_MODES = ['auto', 'dots', 'dither', 'ascii', 'topo', 'oscilloscope', 'radar', 'starfield', 'off'];
  const savedPrefs = (() => { try { return JSON.parse(localStorage.getItem('oxide_prefs') || '{}'); } catch { return {}; } })();
  let state = {
    theme: savedPrefs.theme || 'swiss_dark',
    schemes: Object.assign({ swiss_dark: 0, swiss: 0, carbon: 0, dither: 0, ascii: 0, crt: 0, blueprint: 0 }, savedPrefs.schemes || {}),
    backdropMode: savedPrefs.backdropMode || 'auto',
    simpleMotion: !!savedPrefs.simpleMotion,
    moreOpen: false,
    usageStyle: savedPrefs.usageStyle || 'lines',
    sessions: [],
    workspaces: [],
    activeWorkspacePath: null,
    showArchived: false,
    pendingDeleteId: null,
    streamBuffers: {},
    activeId: null,
    inspector: 'files',
    fsDir: '.',
    fsParent: null,
    fsEntries: [],
    previewPath: null,
    previewContent: null,
    attachments: [],
    gitDiff: { is_git: false, status: '', changed_files: [], diff: '' },
    termLogs: [{ cmd: 'ready', exit_code: 0, stdout: 'OXIDE native shell runner ready. Type any command below.', stderr: '' }],
    settingsOpen: false,
    settingsTab: 'api',
    fontSize: savedPrefs.fontSize || 13,
    uiSize: savedPrefs.uiSize || 'normal',
    defaultAutonomy: savedPrefs.defaultAutonomy || 'ask',
    autoWorktree: savedPrefs.autoWorktree ?? true,
    chime: savedPrefs.chime ?? true,
    osNotify: savedPrefs.osNotify ?? true,
    providers: null,
    quotas: [],
    mcps: [],
    ports: [],
    memory: [],
    voice: null,
    extensions: null,
    pcArmed: false,
    pcLockedApp: null,
    pcWindows: [],
    browserUrl: 'about:blank',
    uiMode: savedPrefs.uiMode || 'simple',
    leftCollapsed: savedPrefs.leftCollapsed ?? false,
    rightCollapsed: savedPrefs.rightCollapsed ?? false,
    search: '',
    editingEntry: null,
    usageOpen: false,
    groupBy: savedPrefs.groupBy || 'recent',
    collapsedGroups: savedPrefs.collapsedGroups || {},
    importScan: null,
    importSel: new Set(),
    importFilter: '',
    importApp: 'all',
    importBusy: false,
    groupTarget: null,
    searchHits: {},
    schedules: [],
    autostart: { enabled: false, supported: false },
    race: { open: false, running: false, merging: false, drivers: ['claude_cli', 'codex_cli'], prompt: '', results: [], judgeDriver: 'claude_cli' }
  };

  const APP_LABEL = { claude_code: 'Claude Code', codex: 'Codex', antigravity: 'Antigravity', gemini_cli: 'Gemini CLI', opencode: 'OpenCode' };
  const appLabel = a => APP_LABEL[a] || a || 'OXIDE';

  const DRIVER_LABEL = {
    auto: 'AUTO',
    claude_cli: 'CLAUDE CODE', codex_cli: 'CODEX', gemini_cli: 'GEMINI CLI', antigravity_cli: 'ANTIGRAVITY', open_code_cli: 'OPENCODE',
    groq_api: 'GROQ', local_server: 'LOCAL GPU', open_ai_compatible: 'OPENAI API', mock: 'OXIDE SIM'
  };
  const driverLabel = d => DRIVER_LABEL[d] || String(d || '?').toUpperCase();

  /** Safe value for an inline handler inside a double-quoted HTML attribute. */
  function jsArg(v) { return esc(JSON.stringify(v)); }
  /** Windows canonical paths come back as \\?\C:\...; show them the normal way. */
  function cleanPath(p) {
    const str = String(p ?? '');
    if (str.startsWith('\\\\?\\UNC\\')) return '\\\\' + str.slice(8);
    if (str.startsWith('\\\\?\\')) return str.slice(4);
    return str;
  }
  function relTime(iso) {
    const d = (Date.now() - new Date(iso).getTime()) / 1000;
    if (!isFinite(d)) return '';
    if (d < 60) return 'now';
    if (d < 3600) return Math.floor(d / 60) + 'm';
    if (d < 86400) return Math.floor(d / 3600) + 'h';
    return Math.floor(d / 86400) + 'd';
  }
  function fmtCountdown(iso) {
    if (!iso) return '—';
    let sec = Math.max(0, Math.floor((new Date(iso).getTime() - Date.now()) / 1000));
    const d = Math.floor(sec / 86400); sec %= 86400;
    const h = Math.floor(sec / 3600); sec %= 3600;
    const m = Math.floor(sec / 60); const s2 = sec % 60;
    if (d > 0) return `${d}d ${h}h ${String(m).padStart(2, '0')}m`;
    if (h > 0) return `${h}h ${String(m).padStart(2, '0')}m`;
    return `${m}m ${String(s2).padStart(2, '0')}s`;
  }
  const pctColor = p => p == null ? 'var(--muted)' : p > 50 ? 'var(--success)' : p > 20 ? 'var(--warning)' : 'var(--error)';

  // Per-launch API token, injected by the daemon into this page (see oxide-daemon/src/auth.rs).
  const OXIDE_TOKEN = document.querySelector('meta[name="oxide-token"]')?.content || '';

  async function api(path, opts = {}) {
    const headers = { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + OXIDE_TOKEN, ...(opts.headers || {}) };
    const res = await fetch(API + path, { ...opts, headers });
    if (res.status === 401) {
      // Daemon restarted with a new per-launch token: reload once to pick it up.
      const last = Number(sessionStorage.getItem('oxide_reauth') || 0);
      if (Date.now() - last > 10000) { sessionStorage.setItem('oxide_reauth', String(Date.now())); location.reload(); }
    }
    if (!res.ok) {
      const err = await res.json().catch(() => ({ error: res.statusText }));
      throw new Error(err.error || res.statusText);
    }
    return res.status === 204 ? null : res.json();
  }

  function activeSession() { return state.sessions.find(s => s.id === state.activeId) || state.sessions[0] || null; }

  function winCmd(cmd) {
    if (window.ipc) window.ipc.postMessage(cmd);
    else toast('Native window control active in oxide.exe desktop app');
  }

  async function bootstrap() {
    applyTheme();
    applyLayout();
    setupComposer();
    document.documentElement.style.fontSize = state.fontSize + 'px';
    applyUiSize();
    if (!window.ipc) {
      const wc = document.getElementById('win-controls');
      if (wc) wc.style.display = 'none';
    }
    try {
      const [health, sessions, workspaces, quotas, providers, models, mcps, voice, memory, ext, ports, schedules, autostart, recovery] = await Promise.all([
        api('/api/health'), api('/api/sessions'), api('/api/workspaces'), api('/api/quotas'), api('/api/providers'),
        api('/api/models'), api('/api/mcps'), api('/api/voice'), api('/api/memory'), api('/api/extensions'), api('/api/ports'),
        api('/api/schedules').catch(() => []),
        api('/api/settings/autostart').catch(() => ({ enabled: false, supported: false })),
        api('/api/recovery').catch(() => ({ recovered_ids: [] })),
        loadPeer()
      ]);
      state.pcArmed = health.pc_control_armed;
      updatePcBadge();
      state.sessions = sessions;
      state.workspaces = workspaces;
      state.quotas = quotas;
      state.providers = providers;
      if (models) Object.assign(MODELS_BY_DRIVER, models);
      state.mcps = mcps;
      state.voice = voice;
      state.memory = memory;
      state.extensions = ext;
      state.ports = ports;
      state.schedules = schedules || [];
      state.autostart = autostart || { enabled: false, supported: false };
      document.getElementById('daemon-status').textContent = `v${health.version} · LIVE`;
      setBrandStatus(true, `OXIDE v${health.version} · connected`);
      if (!state.sessions.length) {
        await createNewSession();
      } else {
        state.sessions.sort((a, b) => new Date(b.updated_at) - new Date(a.updated_at));
        const recId = (recovery?.recovered_ids || []).find(id => state.sessions.some(s => s.id === id));
        state.activeId = recId || state.sessions[0].id;
        const first = state.sessions.find(s => s.id === state.activeId) || state.sessions[0];
        await ensureTimeline(first);
        if (recId) toast(`Recovered ${recovery.recovered_ids.length} interrupted chat(s) after restart`);
      }
      await loadFiles(activeSession()?.repo_path || health.cwd || '.');
      renderAll();
      connectWs();
    } catch (e) {
      document.getElementById('daemon-status').textContent = 'OFFLINE';
      setBrandStatus(false, 'OXIDE daemon offline');
      toast('Daemon unreachable: ' + e.message);
    }
  }

  function connectWs() {
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}/ws?token=${encodeURIComponent(OXIDE_TOKEN)}`);
    ws.onmessage = (e) => {
      const msg = JSON.parse(e.data);
      if (msg.event === 'session_created' || msg.event === 'session_updated') {
        const idx = state.sessions.findIndex(s => s.id === msg.session.id);
        if (idx >= 0) announceStatusChange(state.sessions[idx].status, msg.session);
        if (idx >= 0) state.sessions[idx] = msg.session; else state.sessions.unshift(msg.session);
        if (msg.session.status !== 'thinking' && msg.session.status !== 'running') {
          delete state.streamBuffers[msg.session.id];
        }
        renderAll();
      } else if (msg.event === 'assistant_delta') {
        state.streamBuffers[msg.session_id] = (state.streamBuffers[msg.session_id] || '') + msg.chunk;
        if (msg.session_id === state.activeId) renderTimeline();
        else if (msg.session_id === state.splitId) renderSplitBody();
      } else if (msg.event === 'thinking_delta') {
        const s = state.sessions.find(x => x.id === msg.session_id);
        if (s) { s.thinking_text = msg.text; if (msg.session_id === state.activeId) renderTimeline(); }
      } else if (msg.event === 'timeline_appended') {
        const s = state.sessions.find(x => x.id === msg.session_id);
        if (s && !s.timeline.some(e => e.id && e.id === msg.entry.id)) {
          s.timeline.push(msg.entry);
          if (msg.session_id === state.activeId) renderTimeline();
          else if (msg.session_id === state.splitId) renderSplitBody();
        }
      } else if (msg.event === 'ports_detected') {
        state.ports = msg.ports;
        renderPorts();
      } else if (msg.event === 'session_deleted') {
        // Deleted here, on the server, or on the phone: drop it without a reload.
        state.sessions = state.sessions.filter(s => s.id !== msg.session_id);
        if (state.activeId === msg.session_id) state.activeId = state.sessions.find(s => !s.archived)?.id || state.sessions[0]?.id || null;
        renderAll();
      } else if (msg.event === 'schedules_changed') {
        // Saved, run or moved here, on the phone or on the other machine.
        api('/api/schedules').then(list => {
          state.schedules = list || [];
          if (state.settingsOpen) renderSettings();
        }).catch(() => {});
      } else if (msg.event === 'peer_status') {
        state.peer = { ...(state.peer || {}), pc_online: msg.pc_online, queued: msg.queued || {} };
        renderFleet();
      } else if (msg.event === 'pc_control_halted') {
        state.pcArmed = false;
        updatePcBadge();
        toast('PC CONTROL HALTED: ' + msg.reason);
        if (state.settingsOpen) renderSettings();
      }
    };
    ws.onclose = () => setTimeout(async () => {
      // A restarted daemon rejects our old token; the api() 401 handler reloads the page.
      try { await api('/api/health'); } catch {}
      connectWs();
    }, 2000);
  }

  async function createNewSession() {
    const targetRepo = state.activeWorkspacePath || state.fsDir || '.';
    const norm = p => String(p || '.').replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
    const existingEmpty = state.sessions.find(s =>
      !s.archived &&
      !s.timeline_lazy &&
      (!s.timeline || s.timeline.length === 0) &&
      norm(s.repo_path) === norm(targetRepo)
    );
    if (existingEmpty) {
      state.activeId = existingEmpty.id;
      state.showArchived = false;
      if (state.settingsOpen) toggleSettings();
      renderAll();
      document.getElementById('prompt-input').focus();
      toast('Already in an empty chat');
      return;
    }
    const sess = await api('/api/sessions', {
      method: 'POST',
      body: JSON.stringify({
        repo_path: targetRepo,
        driver: activeSession()?.driver || 'mock',
        autonomy: state.defaultAutonomy || 'ask',
        isolate_worktree: state.autoWorktree ?? true
      })
    });
    if (!state.sessions.some(s => s.id === sess.id)) state.sessions.unshift(sess);
    state.activeId = sess.id;
    state.showArchived = false;
    if (state.settingsOpen) toggleSettings();
    renderAll();
    document.getElementById('prompt-input').focus();
  }

  /* ---------- Slash commands: built-ins + ~/.oxide/prompts/*.md ---------- */
  const SLASH = { prompts: [], loadedFor: null, open: false, items: [], sel: 0 };
  const SLASH_BUILTINS = [
    { name: 'new', description: 'Start a new chat', run: () => createNewSession() },
    { name: 'race', description: 'Race 2–4 drivers side by side and pick or merge', run: () => toggleRaceMode(true) },
    { name: 'plan', description: 'Open Planner → Workers (parallel git worktrees)', run: () => { if (state.uiMode === 'simple') setUiMode('pro'); state.rightCollapsed = false; applyLayout(); setInspector('tasks'); setTimeout(() => document.getElementById('plan-goal-in')?.focus(), 50); } },
    { name: 'compact', description: 'Summarize this chat to free up context', run: () => compactActiveSession() },
    { name: 'export', description: 'Export this chat as Markdown', run: () => exportReport() },
    { name: 'term', description: 'Open the terminal', run: () => { if (state.uiMode === 'simple') setUiMode('pro'); setInspector('term'); } },
    { name: 'web', description: 'Open the agent browser', run: () => { if (state.uiMode === 'simple') setUiMode('pro'); setInspector('web'); } },
    { name: 'prompts', description: 'Open the folder your own /commands live in', run: () => openPromptsFolder() },
  ];

  async function loadSlashPrompts(force) {
    const repo = activeSession()?.repo_path || '';
    if (!force && SLASH.loadedFor === repo) return;
    try { SLASH.prompts = await api('/api/prompts?repo_path=' + encodeURIComponent(repo)); SLASH.loadedFor = repo; }
    catch { SLASH.prompts = []; }
  }

  async function openPromptsFolder() {
    const dir = SLASH.prompts.find(p => p.source === 'oxide')?.path?.replace(/[\\/][^\\/]+$/, '');
    if (!dir) { toast('Add .md files to ~/.oxide/prompts — each becomes a /command'); return; }
    try { await api('/api/fs/reveal', { method: 'POST', body: JSON.stringify({ path: dir }) }); } catch (e) { toast(e.message); }
  }

  function slashMatches(q) {
    const all = [...SLASH_BUILTINS.map(b => ({ ...b, source: 'built-in' })), ...SLASH.prompts];
    const seen = new Set();
    return all.filter(c => !seen.has(c.name) && seen.add(c.name))
      .filter(c => c.name.startsWith(q) || (q.length > 1 && c.name.includes(q)))
      .sort((a, b) => (b.name.startsWith(q) - a.name.startsWith(q)) || a.name.localeCompare(b.name));
  }

  function renderSlash() {
    const pop = document.getElementById('slash-pop');
    if (!pop) return;
    if (!SLASH.open || !SLASH.items.length) { pop.style.display = 'none'; return; }
    pop.style.display = 'block';
    pop.innerHTML = SLASH.items.map((c, i) => `
      <div class="slash-item ${i === SLASH.sel ? 'sel' : ''}" onmousedown="event.preventDefault(); pickSlash(${i})">
        <b>/${esc(c.name)}</b><span class="muted">${esc(c.description || '')}</span><span class="src muted">${esc(c.source)}</span>
      </div>`).join('') + `<div class="muted" style="font-size:10px; padding:4px 8px;">↑↓ choose · Tab/Enter insert · Esc close · your own: ~/.oxide/prompts/*.md</div>`;
    pop.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  }

  function updateSlash() {
    const inp = document.getElementById('prompt-input');
    const m = /^\/([\w-]*)$/.exec(inp.value);
    SLASH.open = !!m;
    if (m) { SLASH.items = slashMatches(m[1].toLowerCase()); SLASH.sel = Math.min(SLASH.sel, Math.max(0, SLASH.items.length - 1)); }
    renderSlash();
  }

  function pickSlash(i) {
    const c = SLASH.items[i];
    const inp = document.getElementById('prompt-input');
    SLASH.open = false; renderSlash();
    if (!c) return;
    if (c.run) { inp.value = ''; c.run(); return; }
    inp.value = '/' + c.name + ' ';
    inp.focus();
  }

  /** `/name args` → the expanded prompt, or null when it isn't a known command. */
  function expandSlash(text) {
    const m = /^\/([\w-]+)(?:\s+([\s\S]*))?$/.exec(text);
    if (!m) return null;
    const name = m[1].toLowerCase(), args = (m[2] || '').trim();
    const builtin = SLASH_BUILTINS.find(b => b.name === name);
    if (builtin) return { run: builtin.run };
    const p = SLASH.prompts.find(x => x.name === name);
    if (!p) return null;
    const body = p.body.includes('$ARGUMENTS') ? p.body.split('$ARGUMENTS').join(args) : (args ? p.body + '\n\n' + args : p.body);
    return { text: body };
  }

  /* ---------- Composer QoL ---------- */
  function setupComposer() {
    const inp = document.getElementById('prompt-input');
    const grow = () => { inp.style.height = 'auto'; inp.style.height = Math.min(inp.scrollHeight, Math.round(innerHeight * 0.4)) + 'px'; };
    inp.addEventListener('input', grow);
    inp.addEventListener('input', () => { if (inp.value.startsWith('/')) loadSlashPrompts().then(updateSlash); else if (SLASH.open) updateSlash(); });
    inp.addEventListener('blur', () => setTimeout(() => { SLASH.open = false; renderSlash(); }, 120));
    inp.addEventListener('keydown', e => {
      if (SLASH.open && SLASH.items.length) {
        if (e.key === 'ArrowDown') { e.preventDefault(); SLASH.sel = (SLASH.sel + 1) % SLASH.items.length; renderSlash(); return; }
        if (e.key === 'ArrowUp') { e.preventDefault(); SLASH.sel = (SLASH.sel - 1 + SLASH.items.length) % SLASH.items.length; renderSlash(); return; }
        if (e.key === 'Tab' || e.key === 'Enter') { e.preventDefault(); pickSlash(SLASH.sel); return; }
        if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); SLASH.open = false; renderSlash(); return; }
      }
      // Up in an empty composer recalls your last prompt in this chat.
      if (e.key === 'ArrowUp' && !inp.value) {
        const s = activeSession();
        const last = [...(s?.timeline || [])].reverse().find(x => x.type === 'user_prompt');
        if (last) { e.preventDefault(); inp.value = last.text; grow(); }
      }
    });
  }

  async function sendPrompt() {
    const inp = document.getElementById('prompt-input');
    let text = inp.value.trim();
    const sess = activeSession();
    if (!text || !sess) return;
    if (text.startsWith('/')) {
      await loadSlashPrompts();
      const cmd = expandSlash(text);
      if (cmd?.run) { inp.value = ''; cmd.run(); return; }
      if (cmd?.text) text = cmd.text;
    }
    if (sess.status === 'thinking' || sess.status === 'running') { toast('Still working — Esc to stop first'); return; }
    inp.value = '';
    inp.style.height = '';
    const attachments = [...state.attachments];
    state.attachments = [];
    renderAttachBar();
    try {
      const res = await api(`/api/sessions/${sess.id}/prompt`, {
        method: 'POST',
        body: JSON.stringify({ text, attachments })
      });
      // A chat that runs on the server: the server runs it and the reply syncs back.
      const updated = res.status && res.session ? res.session : res;
      if (res.status === 'forwarded') toast('Running on the server');
      const idx = state.sessions.findIndex(s => s.id === updated.id);
      if (idx >= 0) state.sessions[idx] = updated;
      refreshQuotas();
      await loadGitDiff(updated.repo_path || state.fsDir);
      renderAll();
      if (state.voice && state.voice.speak_status_updates && 'speechSynthesis' in window) {
        speechSynthesis.speak(new SpeechSynthesisUtterance(`Session ${updated.name} ready for review.`));
      }
    } catch (e) {
      toast('Error: ' + e.message);
    }
  }

  async function stopSession(id) {
    try {
      await api(`/api/sessions/${id}/stop`, { method: 'POST' });
      return true;
    } catch (e) { toast(e.message); return false; }
  }

  async function stopActiveSession() {
    const sess = activeSession();
    if (!sess) return;
    if (await stopSession(sess.id)) toast('Stopped active run');
  }

  const MODELS_BY_DRIVER = {
    auto: ['auto'],
    claude_cli: ['sonnet', 'opus', 'haiku', 'default'],
    codex_cli: ['gpt-5-codex', 'o3', 'o4-mini', 'gpt-5', 'default'],
    gemini_cli: ['gemini-2.5-pro', 'gemini-2.5-flash', 'gemini-2.0-flash', 'default'],
    antigravity_cli: ['default'],
    open_code_cli: ['opencode-default', 'default'],
    groq_api: ['llama-3.3-70b-versatile', 'llama-3.1-8b-instant', 'deepseek-r1-distill-llama-70b', 'qwen-qwq-32b', 'mixtral-8x7b-32768'],
    open_ai_compatible: ['gpt-4.1', 'gpt-4.1-mini', 'o3', 'o4-mini', 'gpt-4o'],
    local_server: ['qwen2.5-coder-32b', 'deepseek-r1:14b', 'llama3.2:latest', 'codellama:13b'],
    mock: ['oxide-sim-v1']
  };

  async function switchDriver(driver, model) {
    const sess = activeSession();
    if (!sess) return;
    const chosenModel = model || (MODELS_BY_DRIVER[driver] && MODELS_BY_DRIVER[driver][0]) || null;
    const updated = await api(`/api/sessions/${sess.id}/driver`, {
      method: 'POST', body: JSON.stringify({ driver, model: chosenModel })
    });
    const idx = state.sessions.findIndex(s => s.id === updated.id);
    if (idx >= 0) state.sessions[idx] = updated;
    renderAll();
    toast(`Driver -> ${driver.toUpperCase()} (${updated.model})`);
  }

  async function switchModel(val) {
    const sess = activeSession();
    if (!sess) return;
    let model = val;
    if (val === '__custom__') {
      const entered = prompt('Enter custom model ID for ' + sess.driver + ':', sess.model || '');
      if (!entered || !entered.trim()) { renderModelPicker(); return; }
      model = entered.trim();
    }
    await switchDriver(sess.driver, model);
  }

  function renderModelPicker() {
    const s = activeSession();
    const sel = document.getElementById('model-select');
    if (!s || !sel) return;
    const list = [...(MODELS_BY_DRIVER[s.driver] || ['default'])];
    if (s.model && !list.includes(s.model)) list.unshift(s.model);
    sel.innerHTML = list.map(m => `<option value="${esc(m)}" ${m === s.model ? 'selected' : ''}>${esc(m)}</option>`).join('')
      + '<option value="__custom__">+ custom model...</option>';
  }

  async function cycleAutonomy() {
    const sess = activeSession();
    if (!sess) return;
    const order = ['ask', 'auto_edit', 'full_auto'];
    const next = order[(order.indexOf(sess.autonomy) + 1) % order.length];
    const updated = await api(`/api/sessions/${sess.id}/autonomy`, {
      method: 'POST', body: JSON.stringify({ autonomy: next })
    });
    const idx = state.sessions.findIndex(s => s.id === updated.id);
    if (idx >= 0) state.sessions[idx] = updated;
    renderHeader();
  }

  async function rewindTo(cp) {
    const sess = activeSession();
    if (!sess) return;
    if (!confirm("Rewind to this reply? Later messages are dropped. If this chat's folder is a git repo, files also go back to how they were after this reply (files made since are removed); your current files are saved in git first.")) return;
    let updated;
    try { updated = await api(`/api/sessions/${sess.id}/rewind/${cp}`, { method: 'POST' }); }
    catch (e) { toast('Rewind failed: ' + e.message); return; }
    const files = updated.rewind_files;
    delete updated.rewind_files;
    const idx = state.sessions.findIndex(s => s.id === updated.id);
    if (idx >= 0) state.sessions[idx] = updated;
    renderAll();
    toast(files ? `Rewound to ${cp}: ${files.restored} file(s) restored, ${files.deleted} removed. Your files from before are kept in git at ${files.undo_ref}` : `Rewound chat to ${cp} (no file snapshot for this reply)`);
  }

  async function resolveGate(gateId, decision) {
    try {
      await api(`/api/gates/${gateId}/resolve`, {
        method: 'POST',
        body: JSON.stringify({ decision })
      });
      toast('Gate -> ' + decision.toUpperCase());
    } catch (e) { toast('Gate error: ' + e.message); }
  }

  async function compactActiveSession() {
    const s = activeSession();
    if (!s) return;
    try {
      const updated = await api(`/api/sessions/${s.id}/compact`, { method: 'POST' });
      const idx = state.sessions.findIndex(x => x.id === updated.id);
      if (idx >= 0) state.sessions[idx] = updated;
      renderAll();
      toast('Compacted session context');
    } catch (e) { toast('Compact error: ' + e.message); }
  }

  async function commitChanges() {
    const s = activeSession();
    if (!s) return;
    const msg = prompt('Git commit message:', `oxide: ${s.name}`);
    if (!msg || !msg.trim()) return;
    try {
      const res = await api(`/api/sessions/${s.id}/commit`, {
        method: 'POST',
        body: JSON.stringify({ message: msg.trim() })
      });
      await loadGitDiff(s.repo_path || state.fsDir);
      renderInspector();
      toast(res.summary || 'Committed changes');
    } catch (e) { toast('Commit error: ' + e.message); }
  }

  async function mergeActiveSession() {
    const s = activeSession();
    if (!s) return;
    try {
      const res = await api(`/api/sessions/${s.id}/merge`, { method: 'POST' });
      if (res.session) {
        const idx = state.sessions.findIndex(x => x.id === res.session.id);
        if (idx >= 0) state.sessions[idx] = res.session;
      }
      await loadGitDiff(s.repo_path || state.fsDir);
      renderAll();
      toast(res.summary || 'Merged session');
    } catch (e) { toast('Merge error: ' + e.message); }
  }

  async function exportReport() {
    const sess = activeSession();
    if (!sess) return;
    const res = await api(`/api/sessions/${sess.id}/report`);
    await navigator.clipboard?.writeText(res.markdown).catch(() => {});
    toast('Copied Markdown Session Report to clipboard');
  }

  async function toggleMcp(id) {
    state.mcps = await api(`/api/mcps/${id}/toggle`, { method: 'POST' });
    renderAll();
    if (state.settingsOpen) renderSettings();
  }

  async function refreshPorts() {
    state.ports = await api('/api/ports');
    renderPorts();
    toast(`Scanned ports (${state.ports.length} active)`);
  }

  async function haltPcControl() {
    await api('/api/pc-control/halt', { method: 'POST' });
    state.pcArmed = false;
    updatePcBadge();
    toast('GLOBAL PC CONTROL HALTED');
    if (state.settingsOpen) renderSettings();
  }

  async function togglePcArm() {
    const res = await api('/api/pc-control/arm', { method: 'POST', body: JSON.stringify({ armed: !state.pcArmed }) });
    state.pcArmed = res.armed;
    updatePcBadge();
    renderSettings();
    toast(state.pcArmed ? 'PC control ON — agents can see the screen; every action still asks at GATE: ASK' : 'PC control OFF');
  }

  /* ===== Chat sync with the always-on server ===== */
  async function loadPeer() {
    try { state.peer = await api('/api/peer/status'); } catch { state.peer = null; }
    return state.peer;
  }
  const syncOn = () => !!state.peer && (state.peer.role === 'server' || state.peer.configured);
  const homeOf = s => s.home || (state.peer?.role === 'server' ? 'server' : 'pc');

  /** SERVER / PC badge for a chat, when this PC syncs with a server. */
  function homePill(s) {
    if (!syncOn()) return '';
    const h = homeOf(s);
    const n = state.peer?.queued?.[s.id] || 0;
    if (h === 'pc' && n > 0) return `<span class="home-pill wait" title="Prompts waiting for the PC">WAITING FOR PC · ${n}</span>`;
    return `<span class="home-pill ${h}" title="Runs on the ${h === 'pc' ? 'PC' : 'server'}">${h === 'pc' ? 'PC' : 'SERVER'}</span>`;
  }

  async function moveHome(id, to) {
    try {
      const s = await api(`/api/sessions/${id}/home`, { method: 'POST', body: JSON.stringify({ to }) });
      if (s?.id) { const i = state.sessions.findIndex(x => x.id === s.id); if (i >= 0) state.sessions[i] = s; }
      toast('Continuing on the ' + (to === 'pc' ? 'PC' : 'server'));
      renderAll();
    } catch (e) { toast(e.message); }
  }

  function peerStatusLine(p) {
    if (!p?.configured) return '<span class="muted">○ Not set up</span>';
    const at = p.last_sync_at ? new Date(p.last_sync_at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) : '—';
    return p.connected
      ? `<span style="color:var(--success);">● Connected</span> <span class="muted">· last sync ${esc(at)} · ${esc(p.server_url || '')}</span>`
      : `<span style="color:var(--error);">✕ Not connected${p.error ? ': ' + esc(p.error) : ''}</span> <span class="muted">· retrying · ${esc(p.server_url || '')}</span>`;
  }

  async function connectPeer() {
    const url = document.getElementById('peer-url').value.trim();
    const code = document.getElementById('peer-code').value.trim();
    const fingerprint = document.getElementById('peer-fp').value.trim() || null;
    if (!url || !code) { toast('Enter the server address and its pairing code'); return; }
    const btn = document.getElementById('peer-connect'); if (btn) btn.disabled = true;
    try {
      state.peer = await api('/api/peer/link', { method: 'PUT', body: JSON.stringify({ url, code, fingerprint }) });
      toast('Linked with the server');
      setTimeout(async () => { await loadPeer(); renderAll(); if (state.settingsTab === 'remote') renderSettings(); }, 1500);
    } catch (e) { toast(e.message); }
    if (state.settingsTab === 'remote') renderSettings();
  }

  async function disconnectPeer() {
    if (!confirm('Stop syncing chats with the server? Chats stay on both machines.')) return;
    try { state.peer = await api('/api/peer/link', { method: 'DELETE' }); } catch (e) { toast(e.message); }
    renderAll();
    if (state.settingsTab === 'remote') renderSettings();
  }

  function syncBlockHtml() {
    const p = state.peer;
    if (!p) return '';
    if (p.role === 'server') {
      return `<div class="box" style="padding:12px; margin-bottom:14px;">
        <strong>SYNC WITH PC</strong>
        <div style="font-size:11px; margin-top:6px;">This is the server. ${p.pc_online ? '<span style="color:var(--success);">● PC connected</span>' : '<span class="muted">○ PC offline</span>'}</div>
        <div class="muted" style="font-size:11px; margin-top:4px;">On the PC, run <code>ox pair --scope peer</code> here and enter the code in the PC's SYNC WITH SERVER block.</div>
      </div>`;
    }
    return `<div class="box" style="padding:12px; margin-bottom:14px;">
      <strong>SYNC WITH SERVER</strong>
      <div class="muted" style="font-size:11px; margin:4px 0 8px;">Keeps every chat the same on this PC, your server and your phone. On the server run <code>ox pair --scope peer</code> for a code.</div>
      <div id="peer-status-line" style="font-size:11px; margin-bottom:8px;">${peerStatusLine(p)}</div>
      ${p.configured
        ? `<button class="pill" onclick="disconnectPeer()">DISCONNECT</button>`
        : `<div class="row" style="gap:6px; flex-wrap:wrap;">
            <input id="peer-url" placeholder="https://oxide-server.your-tailnet.ts.net:4100" style="flex:2; min-width:220px; padding:6px;" />
            <input id="peer-code" placeholder="XXXXX-XXXXX" style="width:120px; padding:6px;" class="mono" />
            <button class="pill pill-primary" id="peer-connect" onclick="connectPeer()">CONNECT</button>
          </div>
          <details style="margin-top:6px; font-size:11px;"><summary class="muted" style="cursor:pointer;">Certificate fingerprint (only for a server without a Tailscale certificate)</summary>
            <input id="peer-fp" placeholder="sha-256 fingerprint shown by ox pair" style="width:100%; padding:6px; margin-top:6px;" class="mono" />
          </details>`}
    </div>`;
  }

  // Keep the status line fresh while the devices tab is open (without wiping typed input).
  setInterval(async () => {
    if (!state.settingsOpen || state.settingsTab !== 'remote' || !state.peer?.configured) return;
    const p = await loadPeer();
    const el = document.getElementById('peer-status-line');
    if (el) el.innerHTML = peerStatusLine(p);
  }, 5000);

  /* ===== DEVICES & REMOTE (Settings 07) ===== */
  const REMOTE = { info: null, devices: [], offer: null, timer: null };

  async function loadRemote() {
    try {
      const [info, devices] = await Promise.all([api('/api/remote'), api('/api/devices')]);
      REMOTE.info = info; REMOTE.devices = devices;
    } catch (e) { toast('Remote settings failed: ' + e.message); }
  }

  async function saveRemote(patch) {
    const cfg = { ...(REMOTE.info?.config || {}), ...patch };
    const btns = document.querySelectorAll('#settings-body .remote-mode');
    btns.forEach(b => b.disabled = true);
    try {
      REMOTE.info = await api('/api/remote', { method: 'PUT', body: JSON.stringify(cfg) });
      const st = REMOTE.info.status;
      toast(st.error ? 'Remote access: ' + st.error : st.running ? 'Remote access on' : 'Remote access off');
    } catch (e) { toast(e.message); }
    REMOTE.offer = null;
    if (state.settingsTab === 'remote') renderSettings();
  }

  async function startPairing(scope) {
    try {
      REMOTE.offer = await api('/api/devices/pair', { method: 'POST', body: JSON.stringify({ scope }) });
      clearInterval(REMOTE.timer);
      REMOTE.timer = setInterval(async () => {
        if (state.settingsTab !== 'remote' || !REMOTE.offer) { clearInterval(REMOTE.timer); return; }
        const left = Math.max(0, Math.round((REMOTE.offer.expires_at - Date.now()) / 1000));
        const el = document.getElementById('pair-left');
        if (el) el.textContent = left ? `expires in ${Math.floor(left / 60)}:${String(left % 60).padStart(2, '0')}` : 'expired';
        // A new device showing up means the code was used.
        const devs = await api('/api/devices').catch(() => null);
        if (devs && devs.length > REMOTE.devices.length) {
          REMOTE.devices = devs; REMOTE.offer = null; clearInterval(REMOTE.timer);
          toast('Paired: ' + devs[0].name); renderSettings();
        } else if (!left) { REMOTE.offer = null; clearInterval(REMOTE.timer); renderSettings(); }
      }, 2000);
    } catch (e) { toast(e.message); }
    renderSettings();
  }

  async function revokeDevice(id, name) {
    if (!confirm(`Remove ${name}? It stops working immediately.`)) return;
    try { await api('/api/devices/' + id, { method: 'DELETE' }); } catch (e) { toast(e.message); }
    await loadRemote(); renderSettings();
  }

  function ago(ms) {
    if (!ms) return 'never';
    const s = Math.round((Date.now() - ms) / 1000);
    return s < 60 ? 'just now' : s < 3600 ? Math.round(s / 60) + ' min ago' : s < 86400 ? Math.round(s / 3600) + ' h ago' : Math.round(s / 86400) + ' d ago';
  }

  async function renderRemoteTab(body) {
    if (!REMOTE.info) { body.innerHTML = '<div class="muted">Loading…</div>'; await loadRemote(); if (state.settingsTab !== 'remote') return; }
    const cfg = REMOTE.info?.config || { mode: 'off', port: 4100, ntfy_topic: '' };
    const st = REMOTE.info?.status || {};
    const modes = [
      ['off', 'OFF', 'Only this PC can reach OXIDE.'],
      ['tailscale', 'TAILSCALE', 'Your devices on your tailnet, from anywhere. Recommended.'],
      ['lan', 'LAN', 'Phones on the same Wi-Fi. Windows may ask to allow it through the firewall.'],
    ];
    const o = REMOTE.offer;
    body.innerHTML = `
      <h3 style="margin-bottom:12px;">07 / DEVICES & REMOTE ACCESS</h3>
      ${syncBlockHtml()}
      <div class="box surface" style="padding:12px; margin-bottom:14px;">
        <strong>REMOTE ACCESS</strong>
        <div class="row" style="gap:6px; margin:8px 0;">
          ${modes.map(([m, label]) => `<button class="pill remote-mode ${cfg.mode === m ? 'pill-primary' : ''}" onclick="saveRemote({mode:'${m}'})">${label}</button>`).join('')}
          <label class="muted" style="font-size:11px; margin-left:auto;">port <input id="remote-port" type="number" value="${cfg.port}" min="1024" max="65535" style="width:70px; padding:3px 6px;" onchange="saveRemote({port: +this.value})" /></label>
        </div>
        <div class="muted" style="font-size:11px;">${esc(modes.find(m => m[0] === cfg.mode)?.[2] || '')}</div>
        <div style="font-size:11px; margin-top:8px;">
          ${st.error ? `<span style="color:var(--error);">✕ ${esc(st.error)}</span>`
            : st.running ? `<span style="color:var(--success);">● Listening (HTTPS)</span> ${st.urls.map(u => `<code>${esc(u)}</code>`).join(' ')}`
            : '<span class="muted">○ Not listening</span>'}
        </div>
        ${st.running ? `<div style="font-size:11px; margin-top:6px;">${st.cert === 'tailscale'
            ? '<span style="color:var(--success);">🔒 Trusted Tailscale certificate</span> <span class="muted">· phones open it with no warning</span>'
            : '<span style="color:var(--warning);">⚠ OXIDE’s own certificate</span> <span class="muted">· a phone browser warns once</span>'}</div>` : ''}
        ${st.note ? `<div class="muted" style="font-size:11px; margin-top:6px;">${esc(st.note)}</div>` : ''}
        ${st.fingerprint && st.cert !== 'tailscale' ? `<div class="muted mono" style="font-size:10px; margin-top:6px; word-break:break-all;">Certificate fingerprint (apps pin this): ${esc(st.fingerprint.match(/.{1,8}/g).join(' '))}</div>` : ''}
        <div class="muted" style="font-size:10px; margin-top:6px;">The remote address serves the phone page and the API, over HTTPS, to paired devices. It never serves this page or its owner token.</div>
      </div>

      <div class="box" style="padding:12px; margin-bottom:14px;">
        <div style="display:flex; justify-content:space-between; align-items:center;">
          <strong>PAIR A DEVICE</strong>
          <span class="row" style="gap:4px;">
            <button class="pill" onclick="startPairing('chat')" title="Chats, approvals, notifications and HALT PC only">+ CHAT ONLY</button>
            <button class="pill pill-primary" onclick="startPairing('full')" title="Also terminal, files, browser and PC control (still gated)">+ FULL ACCESS</button>
          </span>
        </div>
        ${o ? `
          <div class="pair-box" style="margin-top:12px;">
            <div class="qr">${o.qr_svg.replace(/<\?xml[^>]*>/, '')}</div>
            <div>
              <div class="muted" style="font-size:11px;">Scan with your phone's camera to open OXIDE and pair, or type the code on the phone page${st.urls?.[0] ? ` (<code>${esc(st.urls[0])}/phone/</code>)` : ''}:</div>
              <div class="pair-code" style="margin:6px 0;">${esc(o.code.slice(0, 5))}-${esc(o.code.slice(5))}</div>
              <div class="muted" style="font-size:11px;">${o.scope === 'chat' ? 'Chat-only access' : 'Full access'} · works once · <span id="pair-left">expires in 5:00</span></div>
              ${!st.running ? '<div style="font-size:11px; margin-top:8px; color:var(--warning);">Remote access is off, so the code has no address in it. Turn on TAILSCALE or LAN first for a phone.</div>' : ''}
              <button class="act" style="margin-top:10px;" onclick="REMOTE.offer=null; renderSettings();">CANCEL</button>
            </div>
          </div>` : `<div class="muted" style="font-size:11px; margin-top:6px;">A QR code appears here. Each device gets its own key, which you can remove at any time.</div>`}
      </div>

      <div class="box" style="padding:12px; margin-bottom:14px;">
        <strong>PAIRED DEVICES (${REMOTE.devices.length})</strong>
        <div style="margin-top:8px;">
          ${REMOTE.devices.map(d => `
            <div class="dev-row">
              <div>
                <div>${d.platform === 'android' ? '▣' : d.platform === 'web' ? '◫' : '▢'} ${esc(d.name)} <span class="muted" style="font-size:10px;">${d.scope === 'chat' ? 'CHAT ONLY' : 'FULL'}</span></div>
                <div class="muted" style="font-size:10px;">paired ${ago(d.created_at)} · last seen ${ago(d.last_seen)}</div>
              </div>
              <button class="act" style="color:var(--error);" onclick="revokeDevice('${d.id}', ${jsArg(d.name)})">REMOVE</button>
            </div>`).join('') || '<div class="muted" style="font-size:11px;">None yet.</div>'}
        </div>
      </div>

      <div class="box" style="padding:12px;">
        <strong>PHONE NOTIFICATIONS (ntfy)</strong>
        <div class="muted" style="font-size:11px; margin:4px 0 8px;">Works before the OXIDE app exists: install <b>ntfy</b> on your phone and subscribe to a long random topic. You get "needs approval", "finished" and "PC control halted". Only chat titles are sent, never commands or code.</div>
        <div class="row" style="gap:6px;">
          <input id="ntfy-topic" placeholder="topic, e.g. oxide-${Math.random().toString(36).slice(2, 12)}" value="${esc(cfg.ntfy_topic || '')}" style="flex:1; padding:6px;" />
          <input id="ntfy-server" value="${esc(cfg.ntfy_server || 'https://ntfy.sh')}" style="width:170px; padding:6px;" title="ntfy server" />
          <button class="pill pill-primary" onclick="saveRemote({ntfy_topic: document.getElementById('ntfy-topic').value.trim(), ntfy_server: document.getElementById('ntfy-server').value.trim() || 'https://ntfy.sh'})">SAVE</button>
        </div>
      </div>`;
  }

  /* ===== Chime + OS notification when a chat finishes or needs you ===== */
  let audioCtx = null;
  function chime(kind) {
    if (!state.chime) return;
    try {
      audioCtx = audioCtx || new (window.AudioContext || window.webkitAudioContext)();
      const notes = kind === 'attention' ? [880, 660, 880] : kind === 'error' ? [330, 247] : [660, 990];
      const t0 = audioCtx.currentTime;
      notes.forEach((f, i) => {
        const o = audioCtx.createOscillator(), g = audioCtx.createGain();
        o.type = 'sine'; o.frequency.value = f;
        const t = t0 + i * 0.13;
        g.gain.setValueAtTime(0.0001, t);
        g.gain.exponentialRampToValueAtTime(0.12, t + 0.015);
        g.gain.exponentialRampToValueAtTime(0.0001, t + 0.22);
        o.connect(g).connect(audioCtx.destination);
        o.start(t); o.stop(t + 0.25);
      });
    } catch {}
  }

  function osNotify(title, body) {
    if (!state.osNotify) return;
    // In the desktop app the shell shows a native toast (only when the window isn't in front).
    if (window.ipc?.postMessage) { window.ipc.postMessage('notify:' + JSON.stringify({ title, body })); return; }
    if (document.hasFocus() || !('Notification' in window)) return;
    if (Notification.permission === 'granted') new Notification(title, { body });
    else if (Notification.permission !== 'denied') Notification.requestPermission();
  }

  function announceStatusChange(prev, sess) {
    const busy = s => s === 'thinking' || s === 'running';
    const name = sess.name || 'Chat';
    if (sess.status === 'needs_approval' && prev !== 'needs_approval') {
      chime('attention'); osNotify('OXIDE needs your approval', `${name} is waiting at the gate`);
    } else if (busy(prev) && (sess.status === 'ready_to_review' || sess.status === 'idle')) {
      chime('done'); osNotify('OXIDE: done', `${name} finished`);
    } else if (busy(prev) && sess.status === 'error') {
      chime('error'); osNotify('OXIDE: error', `${name} stopped with an error`);
    }
  }

  /** Simple mode shows connection state as a dot on the brand mark instead of text. */
  function setBrandStatus(ok, text) {
    const b = document.getElementById('brand-mark');
    if (!b) return;
    b.classList.toggle('live', ok);
    b.classList.toggle('offline', !ok);
    b.title = text;
  }

  function updatePcBadge() {
    const b = document.getElementById('pc-kill-btn');
    if (!b) return;
    b.classList.toggle('armed', !!state.pcArmed);
    b.title = state.pcArmed ? 'PC control is ON — click to halt it now (or move the mouse to the top-left corner)' : 'PC control is off. Kill switch.';
  }

  /* Live view of the user's own screen in Settings → PC CONTROL. */
  const PCV = { timer: null, busy: false, w: 0, h: 0 };
  async function pcRefresh() {
    const img = document.getElementById('pc-shot');
    if (!img || PCV.busy) return;
    PCV.busy = true;
    try {
      const shot = await api('/api/pc-control/screen');
      img.src = 'data:image/jpeg;base64,' + shot.jpeg_b64;
      PCV.w = shot.width; PCV.h = shot.height;
      const info = document.getElementById('pc-info');
      if (info) info.textContent = `${shot.screen_width}×${shot.screen_height} screen · shown at ${shot.width}×${shot.height} (agents use these coordinates)`;
    } catch (e) { toast('Screen capture failed: ' + e.message); pcLive(false); }
    finally { PCV.busy = false; }
  }
  function pcLive(on) {
    clearInterval(PCV.timer); PCV.timer = null;
    if (on) { pcRefresh(); PCV.timer = setInterval(() => { if (!document.getElementById('pc-shot')) return pcLive(false); pcRefresh(); }, 1500); }
    const btn = document.getElementById('pc-live-btn');
    if (btn) btn.textContent = on ? '■ STOP LIVE' : '● LIVE';
  }
  async function pcClickView(e) {
    if (!state.pcArmed || !PCV.w) return;
    const r = e.currentTarget.getBoundingClientRect();
    const x = (e.clientX - r.left) / r.width * PCV.w, y = (e.clientY - r.top) / r.height * PCV.h;
    try { await api('/api/pc-control/action', { method: 'POST', body: JSON.stringify({ type: 'click', x, y, button: e.button === 2 ? 'right' : 'left' }) }); setTimeout(pcRefresh, 250); }
    catch (err) { toast(err.message); }
  }

  async function addMemoryEntry() {
    const k = document.getElementById('mem-key')?.value.trim();
    const v = document.getElementById('mem-val')?.value.trim();
    if (!k || !v) return;
    await api('/api/memory', { method: 'POST', body: JSON.stringify({ repo_path: '.', key: k, value: v, source_driver: activeSession()?.driver || 'mock' }) });
    state.memory = await api('/api/memory');
    renderInspector();
    toast('Saved to cross-driver memory');
  }

  async function saveVoiceForm() {
    const cfg = {
      stt_backend: document.getElementById('stt-backend').value,
      stt_model: document.getElementById('stt-model').value,
      stt_endpoint: document.getElementById('stt-endpoint').value || null,
      tts_backend: document.getElementById('tts-backend').value,
      tts_voice: document.getElementById('tts-voice').value,
      tts_endpoint: document.getElementById('tts-endpoint').value || null,
      speak_status_updates: document.getElementById('tts-speak').checked
    };
    try {
      state.voice = await api('/api/voice', { method: 'PUT', body: JSON.stringify(cfg) });
      toast('Saved Voice (STT + TTS) config');
    } catch (e) { toast('Validation error: ' + e.message); }
  }

  function toggleSttMic() {
    const SR = window.SpeechRecognition || window.webkitSpeechRecognition;
    if (!SR) { toast('Browser WebSpeech STT unavailable — daemon Whisper ready'); return; }
    const rec = new SR();
    rec.lang = 'en-US';
    document.getElementById('stt-btn').innerHTML = '● <span class="cap">Listening</span>';
    rec.onresult = (e) => {
      document.getElementById('prompt-input').value = e.results[0][0].transcript;
      document.getElementById('stt-btn').innerHTML = '◉ <span class="cap">Mic</span>';
      toast('Transcribed voice prompt');
    };
    rec.onerror = () => { document.getElementById('stt-btn').innerHTML = '◉ <span class="cap">Mic</span>'; };
    rec.start();
  }

  function applyTheme() {
    const app = document.getElementById('app');
    app.setAttribute('data-theme', state.theme);
    const th = THEMES[state.theme];
    const sIdx = state.schemes[state.theme] || 0;
    Object.entries(th.schemes[sIdx].v).forEach(([k, val]) => app.style.setProperty(k, val));
    document.getElementById('theme-select').value = state.theme;
    if (typeof refreshTermThemes === 'function') setTimeout(refreshTermThemes, 0);
    document.getElementById('top-swatches').innerHTML = th.schemes.map((sc, i) =>
      `<button class="swatch ${i === sIdx ? 'active' : ''}" style="background:${sc.dot}" title="${sc.name}" onclick="setTheme('${state.theme}', ${i})"></button>`
    ).join('');
    if (typeof requestBackdropFrame === 'function') requestBackdropFrame();
    if (typeof refreshDiagrams === 'function') setTimeout(refreshDiagrams, 0);
  }

  function persistPrefs() {
    try {
      localStorage.setItem('oxide_prefs', JSON.stringify({
        theme: state.theme,
        schemes: state.schemes,
        backdropMode: state.backdropMode,
        simpleMotion: !!state.simpleMotion,
        fontSize: state.fontSize,
        uiSize: state.uiSize,
        defaultAutonomy: state.defaultAutonomy,
        autoWorktree: state.autoWorktree,
        chime: state.chime,
        osNotify: state.osNotify,
        uiMode: state.uiMode,
        groupBy: state.groupBy,
        collapsedGroups: state.collapsedGroups,
        leftCollapsed: state.leftCollapsed,
        rightCollapsed: state.rightCollapsed,
        usageStyle: state.usageStyle
      }));
    } catch {}
  }

  async function saveProviderSettings() {
    const payload = {
      groq_api_key: document.getElementById('p-groq-key').value.trim(),
      groq_model: document.getElementById('p-groq-model').value.trim() || 'llama-3.3-70b-versatile',
      openai_api_key: document.getElementById('p-openai-key').value.trim(),
      openai_base_url: document.getElementById('p-openai-url').value.trim() || 'https://api.openai.com/v1',
      openai_model: document.getElementById('p-openai-model').value.trim() || 'gpt-4.1',
      gemini_api_key: document.getElementById('p-gemini-key').value.trim(),
      gemini_model: document.getElementById('p-gemini-model').value.trim(),
      codex_model: document.getElementById('p-codex-model').value.trim(),
      claude_model: document.getElementById('p-claude-model').value.trim(),
      local_base_url: document.getElementById('p-local-url').value.trim() || 'http://127.0.0.1:8000/v1',
      local_model: document.getElementById('p-local-model').value.trim() || 'qwen2.5-coder-32b',
      auto_fallback_order: (document.getElementById('p-auto-order')?.value || 'claude_cli,codex_cli,antigravity_cli,gemini_cli,groq_api')
        .split(',').map(s => s.trim()).filter(Boolean)
    };
    try {
      state.providers = await api('/api/providers', { method: 'PUT', body: JSON.stringify(payload) });
      state.quotas = await api('/api/quotas');
      renderAll();
      renderSettings();
      toast('Saved API Keys & Model Overrides');
    } catch (e) { toast('Save error: ' + e.message); }
  }

  /* UI SIZE: BIG and HUGE zoom the whole window (WebView2 page zoom, so the layout reflows)
     and make it chunkier: thicker lines, heavier type, bigger click targets. */
  const UI_SIZES = { normal: 1, big: 1.15, huge: 1.3 };
  function applyUiSize() {
    const size = UI_SIZES[state.uiSize] ? state.uiSize : 'normal';
    document.documentElement.dataset.uiSize = size;
    // In oxide.exe this is WebView2's page zoom. In a plain browser, Ctrl + / - does the zooming.
    if (window.ipc) window.ipc.postMessage('zoom:' + UI_SIZES[size]);
  }
  function setUiSize(size) {
    state.uiSize = size;
    applyUiSize();
    persistPrefs();
    renderSettings();
  }

  function setFontSize(px) {
    state.fontSize = Number(px);
    document.documentElement.style.fontSize = state.fontSize + 'px';
    persistPrefs();
    renderSettings();
  }

  function setTheme(theme, schemeIdx) {
    state.theme = theme;
    if (typeof schemeIdx === 'number') state.schemes[theme] = schemeIdx;
    persistPrefs();
    applyTheme();
    if (state.settingsOpen && state.settingsTab === 'themes') renderSettings();
  }

  function setBackdropMode(m) {
    state.backdropMode = m;
    persistPrefs();
    if (state.settingsOpen && state.settingsTab === 'themes') renderSettings();
    toast('Backdrop -> ' + m.toUpperCase());
  }

