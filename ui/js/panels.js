  /* ---------- Simple / Pro + collapsible rails ---------- */
  function applyLayout() {
    const app = document.getElementById('app');
    app.classList.toggle('mode-simple', state.uiMode === 'simple');
    app.classList.toggle('mode-pro', state.uiMode === 'pro');
    app.classList.toggle('left-collapsed', !!state.leftCollapsed);
    app.classList.toggle('right-collapsed', state.uiMode === 'pro' && !!state.rightCollapsed);
    app.classList.toggle('more-open', state.uiMode === 'simple' && !!state.moreOpen);
    document.querySelectorAll('#mode-seg > button').forEach(b => b.classList.toggle('on', b.dataset.mode === state.uiMode));
    applyModeLabels();
    placeComposerControls();
    if (typeof requestBackdropFrame === 'function') requestBackdropFrame();
    positionSeg('mode-seg');
    setTimeout(() => positionSeg('inspector-tabs'), 320);
    if (typeof placePreviewPane === 'function') placePreviewPane();
  }

  /* Simple mode keeps the same DOM as Pro: a few controls get short labels, and the
     less-used composer controls move into the composer's ⋯ menu (and back for Pro). */
  function applyModeLabels() {
    const simple = state.uiMode === 'simple';
    document.querySelectorAll('#driver-select option').forEach(o => {
      if (!o.dataset.pro) o.dataset.pro = o.textContent;
      o.textContent = simple && o.dataset.simple ? o.dataset.simple : o.dataset.pro;
    });
    const input = document.getElementById('prompt-input');
    if (input) {
      if (!input.dataset.pro) input.dataset.pro = input.placeholder;
      input.placeholder = simple ? 'Ask anything…  (/ for commands, Ctrl+K for everything else)' : input.dataset.pro;
    }
  }
  const COMPOSER_MOVABLE = ['model-select', 'autonomy-btn', 'race-btn', 'compact-btn', 'export-btn'];
  const composerHomes = {};
  function placeComposerControls() {
    const menu = document.getElementById('composer-more');
    if (!menu) return;
    for (const id of COMPOSER_MOVABLE) {
      const el = document.getElementById(id);
      if (!el) continue;
      if (!composerHomes[id]) composerHomes[id] = { parent: el.parentNode, next: el.nextSibling };
      if (state.uiMode === 'simple') { if (el.parentNode !== menu) menu.appendChild(el); }
      else if (el.parentNode !== composerHomes[id].parent) composerHomes[id].parent.insertBefore(el, composerHomes[id].next);
    }
    if (state.uiMode !== 'simple') closeComposerMore();
  }
  function toggleComposerMore(e) {
    e?.stopPropagation();
    const menu = document.getElementById('composer-more');
    menu.classList.toggle('open');
  }
  function closeComposerMore() { document.getElementById('composer-more')?.classList.remove('open'); }
  addEventListener('click', e => {
    if (!e.target.closest?.('#composer-more, #composer-more-btn')) closeComposerMore();
  });
  function toggleMoreMenu() {
    state.moreOpen = !state.moreOpen;
    applyLayout();
  }
  function setUiMode(mode) {
    if (state.uiMode === mode) return;
    state.uiMode = mode;
    persistPrefs();
    applyLayout();
    renderHeader();
    toast(mode === 'simple' ? 'Simple mode: just the chat' : 'Pro mode: full control center');
  }
  function toggleRail(side) {
    if (side === 'left') state.leftCollapsed = !state.leftCollapsed;
    else if (state.uiMode === 'simple') { state.rightCollapsed = false; setUiMode('pro'); }
    else state.rightCollapsed = !state.rightCollapsed;
    persistPrefs();
    applyLayout();
    renderHeader();
  }
  /** Slides a segmented control's indicator under its active button. */
  function positionSeg(id) {
    const seg = document.getElementById(id);
    const ind = seg?.querySelector('.seg-ind');
    const on = seg?.querySelector('button.on');
    if (!ind) return;
    if (!on || !on.offsetWidth) { ind.style.width = '0px'; return; }
    ind.style.width = on.offsetWidth + 'px';
    ind.style.transform = `translateX(${on.offsetLeft - 2}px)`;
  }
  addEventListener('resize', () => { positionSeg('mode-seg'); positionSeg('inspector-tabs'); });

  function toggleSettings() {
    state.settingsOpen = !state.settingsOpen;
    document.getElementById('workspace-pane').style.display = state.settingsOpen ? 'none' : 'flex';
    document.getElementById('settings-view').classList.toggle('open', state.settingsOpen);
    if (state.settingsOpen) renderSettings();
  }

  function openSettings(tab) {
    state.settingsTab = tab;
    if (!state.settingsOpen) toggleSettings(); else renderSettings();
  }

  function setSettingsTab(tab) { state.settingsTab = tab; renderSettings(); bounceEl('settings-body', 'anim-panel'); }
  function setInspector(tab) {
    if (tab !== 'web') webDisconnect();
    state.inspector = tab; renderInspector(); bounceEl('inspector-body', 'anim-panel');
  }
  function bounceEl(id, cls) { const el = document.getElementById(id); if (!el) return; el.classList.remove(cls); void el.offsetWidth; el.classList.add(cls); }

  async function loadFiles(dir) {
    try {
      const res = await api('/api/fs/list?path=' + encodeURIComponent(dir || '.'));
      state.fsDir = res.dir;
      state.fsParent = res.parent || null;
      state.fsEntries = res.entries;
      state.previewPath = null;
      state.previewContent = null;
      res.dir = cleanPath(res.dir);
      if (res.parent) res.parent = cleanPath(res.parent);
      const parts = res.dir.replace(/\\/g, '/').split('/').filter(Boolean);
      const shortName = parts[parts.length - 1] || res.dir;
      document.getElementById('folder-pill').textContent = 'DIR: ' + shortName;
      document.getElementById('folder-pill').title = res.dir;
      await loadGitDiff(res.dir);
      if (state.inspector === 'files' || state.inspector === 'diff') renderInspector();
    } catch (e) { toast('FS error: ' + e.message); }
  }

  async function loadGitDiff(dir) {
    try {
      state.gitDiff = await api('/api/git/diff?path=' + encodeURIComponent(dir || state.fsDir || '.'));
    } catch {}
  }

  async function previewFile(path) {
    // Pages, images, PDFs and documents open in the preview panel when they're in the chat's folder.
    if (previewKind(path) && await openPreview(path, { quiet: true })) return;
    try {
      const res = await api('/api/fs/read?path=' + encodeURIComponent(path));
      state.previewPath = res.path;
      state.previewContent = res.content;
      state.inspector = 'files';
      renderInspector();
    } catch (e) { toast('Read error: ' + e.message); }
  }

  async function revealInExplorer(path) {
    try {
      await api('/api/fs/reveal', { method: 'POST', body: JSON.stringify({ path }) });
      toast('Opened in File Explorer');
    } catch (e) { toast('Reveal error: ' + e.message); }
  }

  async function pickAttachmentFiles() {
    try {
      const res = await api('/api/fs/pick-file', { method: 'POST' });
      (res.paths || []).forEach(attachPath);
    } catch (e) { toast('Attach error: ' + e.message); }
  }

  function attachPath(p) {
    if (!p || state.attachments.includes(p)) return;
    state.attachments.push(p);
    renderAttachBar();
    toast('Attached: ' + p.split(/[\\/]/).pop());
  }

  function removeAttachment(idx) {
    state.attachments.splice(idx, 1);
    renderAttachBar();
  }

  function renderAttachBar() {
    const bar = document.getElementById('attach-bar');
    if (!bar) return;
    if (!state.attachments.length) { bar.style.display = 'none'; bar.innerHTML = ''; return; }
    bar.style.display = 'flex';
    bar.innerHTML = `<span class="muted" style="font-size:11px;">ATTACHED:</span>` + state.attachments.map((p, i) => `
      <span class="pill" style="display:inline-flex; align-items:center; gap:5px;">
        <span title="${esc(p)}">${esc(p.split(/[\\/]/).pop())}</span>
        <button onclick="removeAttachment(${i})" style="color:var(--error);">×</button>
      </span>
    `).join('');
  }

  async function runShellCmd() {
    const inp = document.getElementById('term-cmd-in');
    const command = inp?.value.trim();
    if (!command) return;
    inp.value = '';
    try {
      const res = await api('/api/shell/run', { method: 'POST', body: JSON.stringify({ cwd: state.fsDir, command }) });
      state.termLogs.push({ cmd: command, ...res });
      renderInspector();
    } catch (e) { toast('Shell error: ' + e.message); }
  }

  /* ===== AGENT BROWSER (headless Edge/Chrome over CDP, shown as a live screencast) ===== */
  const WEB = { ws: null, img: null, url: '', title: '', running: false, error: '', frames: 0, stopped: false };

  function webConnect() {
    if (WEB.ws && WEB.ws.readyState <= 1) return;
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}/api/browser/ws?token=${encodeURIComponent(OXIDE_TOKEN)}`);
    WEB.ws = ws;
    WEB.error = '';
    ws.onmessage = e => {
      const m = JSON.parse(e.data);
      if (m.type === 'frame') {
        if (!WEB.img) return;
        WEB.img.src = 'data:image/jpeg;base64,' + m.data;
        if (!WEB.frames++) renderWebChrome();
      } else if (m.type === 'state') {
        Object.assign(WEB, { running: m.running, url: m.url, title: m.title });
        renderWebChrome();
      } else if (m.type === 'error') {
        WEB.error = m.message;
        toast(m.message);
        renderWebChrome();
      }
    };
    ws.onclose = () => { if (WEB.ws === ws) WEB.ws = null; };
  }
  function webDisconnect() { if (WEB.ws) { const w = WEB.ws; WEB.ws = null; w.close(); } }
  function webSend(msg) {
    WEB.stopped = false;
    if (WEB.ws?.readyState === 1) WEB.ws.send(JSON.stringify(msg));
    else { webConnect(); WEB.ws.addEventListener('open', () => WEB.ws.send(JSON.stringify(msg)), { once: true }); }
  }
  function webOpen(url) {
    if (state.uiMode === 'simple') setUiMode('pro');
    state.rightCollapsed = false; applyLayout();
    setInspector('web');
    webSend({ type: 'navigate', url });
  }
  function webGo() { const v = document.getElementById('web-url-in')?.value.trim(); if (v) webSend({ type: 'navigate', url: v }); }
  async function webStop() {
    webDisconnect();
    try { await api('/api/browser/close', { method: 'POST' }); } catch {}
    Object.assign(WEB, { running: false, url: '', title: '', frames: 0, stopped: true });
    if (WEB.img) WEB.img.removeAttribute('src');
    renderInspector();
  }

  function renderWebChrome() {
    const st = document.getElementById('web-status');
    if (st) st.innerHTML = WEB.error ? `<span style="color:var(--error);">${esc(WEB.error)}</span>`
      : WEB.running ? `<span style="color:var(--success);">●</span> ${esc(WEB.title || 'Untitled')}` : '<span class="muted">○ not started</span>';
    const inp = document.getElementById('web-url-in');
    if (inp && document.activeElement !== inp && WEB.url) inp.value = WEB.url === 'about:blank' ? '' : WEB.url;
    const empty = document.getElementById('web-empty');
    if (empty) empty.style.display = WEB.frames ? 'none' : 'flex';
  }

  function webKey(e) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const special = ['Enter', 'Tab', 'Backspace', 'Escape', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Delete'];
    if (special.includes(e.key)) { e.preventDefault(); webSend({ type: 'key', key: e.key }); }
    else if (e.key.length === 1) { e.preventDefault(); webSend({ type: 'type', text: e.key }); }
  }

  function renderWebTab(body) {
    body.innerHTML = `
      <div style="display:flex; flex-direction:column; gap:6px;">
        <div class="row" style="gap:4px;">
          <button class="pill" style="padding:2px 6px;" onclick="webSend({type:'back'})" title="Back">◀</button>
          <button class="pill" style="padding:2px 6px;" onclick="webSend({type:'forward'})" title="Forward">▶</button>
          <button class="pill" style="padding:2px 6px;" onclick="webSend({type:'reload'})" title="Reload">↻</button>
          <input id="web-url-in" placeholder="URL or localhost:3000" value="${esc(WEB.url && WEB.url !== 'about:blank' ? WEB.url : '')}" onkeydown="if(event.key==='Enter') webGo();" style="flex:1; min-width:0; padding:5px 8px; font-size:11px;" />
          <button class="pill pill-primary" onclick="webGo()">GO</button>
        </div>
        <div class="muted" style="font-size:10px; display:flex; justify-content:space-between; gap:6px; align-items:center;">
          <span id="web-status" style="overflow:hidden; text-overflow:ellipsis; white-space:nowrap;"></span>
          <span class="row" style="gap:4px; flex-shrink:0;">
            ${state.ports.map(p => `<button class="act" onclick="webSend({type:'navigate', url:${jsArg(p.url)}})">:${p.port}</button>`).join('')}
            <button class="act" onclick="refreshPorts()" title="Rescan localhost dev ports">↻ PORTS</button>
            <button class="act" onclick="webStop()" title="Close the agent browser">■ STOP</button>
          </span>
        </div>
        <div id="web-view" class="web-view" tabindex="0" title="Click, scroll and type here to use the page"></div>
        <div class="muted" style="font-size:10px; line-height:1.5;">Agent browser: a separate headless Edge/Chrome with its own profile (none of your logins). Agents on API drivers can open, read, click and type here — opening, clicking and typing ask for approval at GATE: ASK.</div>
      </div>`;
    const view = document.getElementById('web-view');
    if (!WEB.img) {
      WEB.img = document.createElement('img');
      WEB.img.alt = 'Agent browser view';
      WEB.img.draggable = false;
    }
    view.appendChild(WEB.img);
    view.insertAdjacentHTML('beforeend', `<div id="web-empty" class="web-empty">${WEB.error ? esc(WEB.error) : WEB.stopped ? 'Agent browser stopped.<br>Enter a URL and press GO to start it again.' : 'Starting the agent browser…<br>Enter a URL above, or click a dev-port button.'}</div>`);
    view.onclick = e => {
      const r = WEB.img.getBoundingClientRect();
      view.focus();
      if (!WEB.frames) return;
      webSend({ type: 'click', x: (e.clientX - r.left) / r.width, y: (e.clientY - r.top) / r.height });
    };
    view.onwheel = e => { e.preventDefault(); webSend({ type: 'scroll', dy: e.deltaY }); };
    view.onkeydown = webKey;
    renderWebChrome();
    // Viewing starts the browser; after STOP it stays off until GO or a link is opened.
    if (!WEB.stopped) webConnect();
  }

  /* ===== REAL TERMINALS (PTY over WebSocket, rendered by xterm.js) ===== */
  // Each terminal's element lives outside the inspector's re-rendered HTML and is moved
  // into place on render, so the shell survives re-renders and tab switches.
  const TERMS = new Map();
  let activeTermId = null;
  let termRO = null;

  function termTheme() {
    const css = getComputedStyle(document.getElementById('app'));
    const v = n => css.getPropertyValue(n).trim();
    return {
      background: v('--term-bg') || '#0b0b0b',
      foreground: v('--fg') || '#e6e6e6',
      cursor: v('--primary') || '#c6ff00',
      cursorAccent: '#000000',
      selectionBackground: (v('--primary') || '#c6ff00') + '55',
    };
  }
  function refreshTermThemes() { for (const t of TERMS.values()) t.term.options.theme = termTheme(); }

  async function syncTerminals() {
    try {
      const list = await api('/api/term');
      for (const info of list) if (!TERMS.has(info.id)) attachTerminal(info);
      if (!activeTermId || !TERMS.has(activeTermId)) activeTermId = list[0]?.id || null;
    } catch (e) { toast('Terminal list failed: ' + e.message); }
  }

  async function newTerminal(cwd) {
    try {
      const info = await api('/api/term', { method: 'POST', body: JSON.stringify({ cwd: cwd || activeSession()?.repo_path || state.fsDir || null, cols: 100, rows: 30 }) });
      attachTerminal(info);
      activeTermId = info.id;
      if (state.inspector === 'term') renderInspector();
      return info.id;
    } catch (e) { toast('Could not start terminal: ' + e.message); return null; }
  }

  function attachTerminal(info) {
    if (typeof Terminal === 'undefined') { toast('Terminal library failed to load'); return; }
    const el = document.createElement('div');
    el.className = 'xterm-host';
    // UMD builds: xterm 6 puts the class on window.Terminal, older ones a namespace.
    const TermCtor = window.Terminal?.Terminal || window.Terminal;
    const FitCtor = window.FitAddon?.FitAddon || window.FitAddon;
    const term = new TermCtor({
      fontFamily: getComputedStyle(document.getElementById('app')).getPropertyValue('--font-mono').trim() || 'Consolas, monospace',
      fontSize: 12, cursorBlink: true, scrollback: 5000, theme: termTheme(), allowTransparency: false,
    });
    const fit = new FitCtor();
    term.loadAddon(fit);
    const t = { info, term, fit, el, ws: null, opened: false, dead: !info.alive };
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}/api/term/${info.id}/ws?token=${encodeURIComponent(OXIDE_TOKEN)}`);
    ws.binaryType = 'arraybuffer';
    // Sizes set before the socket opened were not sent; tell the shell the real size now.
    ws.onopen = () => ws.send(JSON.stringify({ type: 'resize', cols: term.cols, rows: term.rows }));
    ws.onmessage = e => term.write(typeof e.data === 'string' ? e.data : new Uint8Array(e.data));
    ws.onclose = () => { t.dead = true; if (state.inspector === 'term') renderTermTabs(); };
    term.onData(d => { if (ws.readyState === 1) ws.send(JSON.stringify({ type: 'input', data: d })); });
    term.onResize(({ cols, rows }) => { if (ws.readyState === 1) ws.send(JSON.stringify({ type: 'resize', cols, rows })); });
    t.ws = ws;
    TERMS.set(info.id, t);
  }

  async function killTerminal(id, ev) {
    ev?.stopPropagation();
    const t = TERMS.get(id);
    try { await api(`/api/term/${id}`, { method: 'DELETE' }); } catch {}
    if (t) { t.ws?.close(); t.term.dispose(); t.el.remove(); TERMS.delete(id); }
    if (activeTermId === id) activeTermId = [...TERMS.keys()].pop() || null;
    renderInspector();
  }

  function renderTermTabs() {
    const box = document.getElementById('term-tabs');
    if (!box) return;
    box.innerHTML = [...TERMS.values()].map(t => `
      <button class="term-tab ${t.info.id === activeTermId ? 'on' : ''} ${t.dead ? 'dead' : ''}" onclick="activeTermId='${t.info.id}'; renderInspector();" title="${esc(cleanPath(t.info.cwd))}">
        ▸ ${esc(t.info.title)} <span onclick="killTerminal('${t.info.id}', event)" title="Close terminal" style="color:var(--muted);">×</span>
      </button>`).join('') + `<button class="pill" style="padding:1px 8px;" onclick="newTerminal()" title="New terminal in the chat's folder">+</button>`;
  }

  async function renderTerminalTab(body) {
    body.innerHTML = `
      <div style="display:flex; flex-direction:column; gap:6px; height:100%;">
        <div id="term-tabs" class="term-tabs"></div>
        <div id="term-slot" class="term-slot"><div class="muted mono" style="font-size:11px; padding:8px;">Starting shell…</div></div>
        <div class="muted" style="font-size:10px;">Real shell (PowerShell on Windows) in the chat's folder. Code blocks in replies have <b>▶ TERM</b> to paste them here — nothing runs until you press Enter. Terminals named <b>agent …</b> are the ones Claude Code / Codex use through OXIDE.</div>
      </div>`;
    // Always look: CLI agents open their own terminals through the MCP server.
    await syncTerminals();
    if (!TERMS.size) await newTerminal();
    if (state.inspector !== 'term') return;
    renderTermTabs();
    const slot = document.getElementById('term-slot');
    const t = TERMS.get(activeTermId);
    if (!slot || !t) return;
    slot.innerHTML = '';
    slot.appendChild(t.el);
    if (!t.opened) { t.term.open(t.el); t.opened = true; }
    termRO?.disconnect();
    termRO = new ResizeObserver(() => { try { t.fit.fit(); } catch {} });
    termRO.observe(slot);
    requestAnimationFrame(() => { try { t.fit.fit(); } catch {} t.term.focus(); });
  }

  /** Pastes text into the active terminal (opening one if needed). It does not press Enter. */
  async function sendToTerminal(text) {
    if (state.uiMode === 'simple') setUiMode('pro');
    state.rightCollapsed = false; applyLayout();
    if (!TERMS.size) await syncTerminals();
    if (!activeTermId) await newTerminal();
    setInspector('term');
    const t = TERMS.get(activeTermId);
    if (!t) return;
    const send = () => t.ws.send(JSON.stringify({ type: 'input', data: text.replace(/\r?\n/g, '\r').replace(/\r$/, '') }));
    if (t.ws.readyState === 1) send(); else t.ws.addEventListener('open', send, { once: true });
    toast('Pasted into the terminal — press Enter to run');
  }
  function runCodeInTerm(idx) { const code = COPY_STORE.get('code:' + idx); if (code) sendToTerminal(code); }

  function requestDeleteSession(id, ev) {
    ev.stopPropagation();
    const s = state.sessions.find(x => x.id === id);
    if (!s) return;
    state.pendingDeleteId = id;
    document.getElementById('delete-modal-text').textContent = `This will permanently remove "${s.name}" and its timeline from SQLite. (Use Archive if you want to keep it.)`;
    document.getElementById('delete-overlay').classList.add('open');
  }

  function closeDeleteModal() {
    state.pendingDeleteId = null;
    document.getElementById('delete-overlay').classList.remove('open');
  }

  async function confirmDeleteSession() {
    const id = state.pendingDeleteId;
    closeDeleteModal();
    if (!id) return;
    try {
      await api(`/api/sessions/${id}`, { method: 'DELETE' });
      state.sessions = state.sessions.filter(s => s.id !== id);
      if (state.activeId === id) state.activeId = state.sessions.find(s => !s.archived)?.id || state.sessions[0]?.id || null;
      if (!state.sessions.length) await createNewSession();
      else renderAll();
      toast('Deleted chat permanently');
    } catch (e) { toast('Delete error: ' + e.message); }
  }

  async function toggleArchiveSession(id, ev) {
    ev.stopPropagation();
    try {
      const updated = await api(`/api/sessions/${id}/archive`, { method: 'POST' });
      const idx = state.sessions.findIndex(s => s.id === updated.id);
      if (idx >= 0) state.sessions[idx] = updated;
      renderAll();
      toast(updated.archived ? 'Archived chat' : 'Restored chat from archive');
    } catch (e) { toast('Archive error: ' + e.message); }
  }

  async function addWorkspaceFolder() {
    try {
      const res = await api('/api/fs/pick-folder', { method: 'POST' });
      if (!res.path) return;
      const ws = await api('/api/workspaces', { method: 'POST', body: JSON.stringify({ path: res.path }) });
      if (!state.workspaces.some(w => w.path === ws.path)) state.workspaces.push(ws);
      await selectWorkspace(ws.path);
      toast('Added workspace: ' + ws.name);
    } catch (e) { toast('Workspace error: ' + e.message); }
  }

  async function selectWorkspace(path) {
    state.activeWorkspacePath = path;
    if (path) {
      await loadFiles(path);
    }
    renderFleet();
  }

  async function saveLinkedLimits() {
    const num = id => { const el = document.getElementById(id); if (!el || el.value === '') return null; const v = parseFloat(el.value); return isFinite(v) ? Math.max(0, Math.min(100, v)) : null; };
    const payload = state.quotas.map((q, idx) => {
      const wr = document.getElementById(`q-wr-${idx}`)?.value;
      const bud = document.getElementById(`q-bud-${idx}`);
      return {
        provider: q.provider,
        five_hour_percent_remaining: num(`q-5h-${idx}`),
        weekly_percent_remaining: num(`q-wk-${idx}`),
        weekly_resets_at: wr ? new Date(wr).toISOString() : null,
        usd_monthly_budget: bud && bud.value !== '' ? parseFloat(bud.value) : (q.usd_monthly_budget ?? null)
      };
    });
    try {
      state.quotas = await api('/api/quotas', { method: 'PUT', body: JSON.stringify(payload) });
      renderAll();
      renderSettings();
      toast('Saved usage calibration');
    } catch (e) { toast('Save error: ' + e.message); }
  }

  /* ---------- Usage: pill, dock, popover ---------- */
  async function refreshQuotas() {
    try { state.quotas = await api('/api/quotas'); renderUsagePill(); renderUsageDock(); if (state.usageOpen) renderUsagePopover(); } catch {}
  }

  const SUBSCRIPTION_DRIVERS = ['claude_cli', 'codex_cli', 'gemini_cli'];
  function quotaFor(driver) { return state.quotas.find(q => q.driver === driver); }
  /** The window that will run out first: the lowest known %, else the soonest reset. */
  function tightestWindow(q) {
    const ws = (q?.windows || []);
    const known = ws.filter(w => w.percent_remaining != null).sort((a, b) => a.percent_remaining - b.percent_remaining);
    return known[0] || ws.filter(w => w.resets_at).sort((a, b) => new Date(a.resets_at) - new Date(b.resets_at))[0] || ws[0] || null;
  }
  function barHtml(w) {
    const p = w?.percent_remaining;
    return `<div class="qbar ${p == null ? 'unknown' : ''}" title="${p == null ? '% unknown — calibrate in Settings → Usage' : Math.round(p) + '% left'}"><i style="width:${p == null ? 100 : Math.max(2, p)}%; background:${pctColor(p)};"></i></div>`;
  }
  function usageRows(q) {
    if (!q.windows?.length) return `<div class="muted" style="font-size:10px;">${esc(q.note || 'No limits reported.')}</div>`;
    return q.windows.map(w => `
      <div class="q-row">
        <span>${esc(w.label.toUpperCase())} <span class="src ${esc(w.source)}">${w.source === 'live' ? 'LIVE' : w.source === 'estimated' ? 'EST' : w.source === 'manual' ? 'MAN' : '?'}</span></span>
        ${barHtml(w)}
        <span style="text-align:right; min-width:92px;">
          <strong style="color:${pctColor(w.percent_remaining)};">${w.percent_remaining == null ? '—' : Math.round(w.percent_remaining) + '%'}</strong>
          <span class="muted"> · ${w.resets_at ? `<span class="cd" data-at="${esc(w.resets_at)}">${fmtCountdown(w.resets_at)}</span>` : (w.label === '5h' ? 'idle' : '—')}</span>
        </span>
      </div>`).join('');
  }

  function renderUsagePill() {
    const pill = document.getElementById('top-quota-pill');
    if (!pill) return;
    const s = activeSession();
    const q = s && quotaFor(s.driver);
    if (q && SUBSCRIPTION_DRIVERS.includes(q.driver) && q.windows?.length) {
      const w = tightestWindow(q);
      pill.innerHTML = `<span class="mini-bars">${esc(driverLabel(q.driver))} ${esc(w.label)} ${barHtml(w)} ${w.percent_remaining != null ? Math.round(w.percent_remaining) + '%' : ''}${w.resets_at ? ` · <span class="cd" data-at="${esc(w.resets_at)}">${fmtCountdown(w.resets_at)}</span>` : ''}</span>`;
    } else {
      const totalUsd = state.quotas.reduce((acc, x) => acc + (x.usd_spent_today || 0), 0);
      pill.innerHTML = `<span class="cap">Usage</span> · $${totalUsd.toFixed(2)} <span class="cap">today</span>`;
    }
  }

  function toggleUsageStyle(ev) {
    ev?.stopPropagation();
    state.usageStyle = state.usageStyle === 'circles' ? 'lines' : 'circles';
    persistPrefs();
    renderUsageDock();
  }

  function circleHtml(q, w) {
    const p = w?.percent_remaining;
    const pct = p == null ? 100 : Math.max(0, Math.min(100, p));
    const r = 14, c = 2 * Math.PI * r;
    const off = c * (1 - pct / 100);
    const col = pctColor(p);
    const shortName = q.driver === 'claude_cli' ? 'CLD' : q.driver === 'codex_cli' ? 'CDX' : q.driver === 'gemini_cli' ? 'GEM' : driverLabel(q.driver).slice(0, 3);
    return `<span style="display:flex; flex-direction:column; align-items:center; gap:3px; min-width:0;" title="${esc(q.provider)}: ${p == null ? '% unknown' : Math.round(p) + '% left'}">
      <svg width="36" height="36" viewBox="0 0 36 36" style="display:block;">
        <circle cx="18" cy="18" r="${r}" fill="none" stroke="var(--border)" stroke-width="3"></circle>
        <circle cx="18" cy="18" r="${r}" fill="none" stroke="${col}" stroke-width="3" stroke-linecap="round"
          stroke-dasharray="${c.toFixed(1)}" stroke-dashoffset="${off.toFixed(1)}"
          transform="rotate(-90 18 18)" style="transition:stroke-dashoffset 320ms var(--ease); opacity:${p == null ? 0.45 : 1};"></circle>
        <text x="18" y="21" text-anchor="middle" fill="var(--fg)" font-size="8.5" font-weight="700" font-family="var(--font-mono)">${esc(shortName)}</text>
      </svg>
      <span class="muted" style="font-size:9.5px; white-space:nowrap;">${w?.resets_at ? `<span class="cd" data-at="${esc(w.resets_at)}">${fmtCountdown(w.resets_at)}</span>` : '—'}</span>
    </span>`;
  }

  function renderUsageDock() {
    const dock = document.getElementById('usage-dock');
    if (!dock) return;
    const subs = state.quotas.filter(q => SUBSCRIPTION_DRIVERS.includes(q.driver) && q.connected);
    const isCircles = state.usageStyle === 'circles';
    const header = `<span style="display:flex; justify-content:space-between; align-items:center; width:100%;">
      <span class="muted" style="letter-spacing:.1em;">USAGE ▸</span>
      <span class="act" style="padding:1px 5px; font-size:10px;" onclick="toggleUsageStyle(event)" title="Switch between 3 circles and 3 lines">${isCircles ? '═══' : '○○○'}</span>
    </span>`;
    if (!subs.length) {
      dock.innerHTML = header + '<span class="muted">No subscription CLIs found</span>';
      return;
    }
    if (isCircles) {
      dock.innerHTML = header + `<span style="display:grid; grid-template-columns:repeat(${Math.min(3, subs.length)}, 1fr); gap:6px; padding-top:4px;">`
        + subs.slice(0, 3).map(q => circleHtml(q, tightestWindow(q))).join('')
        + `</span>`;
    } else {
      dock.innerHTML = header + subs.slice(0, 3).map(q => {
        const w = tightestWindow(q);
        return `<span style="display:grid; grid-template-columns: 70px 1fr auto; gap:6px; align-items:center;">
          <span>${esc(driverLabel(q.driver))}</span>${barHtml(w)}
          <span class="muted">${w?.resets_at ? `<span class="cd" data-at="${esc(w.resets_at)}">${fmtCountdown(w.resets_at)}</span>` : '—'}</span>
        </span>`;
      }).join('');
    }
  }

  function renderUsagePopover() {
    const pop = document.getElementById('usage-popover');
    const s = activeSession();
    const ordered = [...state.quotas].sort((a, b) => (b.driver === s?.driver) - (a.driver === s?.driver));
    pop.innerHTML = `
      <div style="display:flex; justify-content:space-between; align-items:center; margin-bottom:10px;">
        <strong style="letter-spacing:.08em;">USAGE & RESETS</strong>
        <span class="row" style="gap:4px;">
          <button class="act" onclick="refreshQuotas()" title="Re-read the CLI logs">↻</button>
          <button class="act" onclick="closeUsagePopover(); openSettings('usage');">CALIBRATE</button>
        </span>
      </div>
      ${ordered.map(q => `
        <div class="q-card ${q.driver === s?.driver ? 'active' : ''}">
          <div style="display:flex; justify-content:space-between; align-items:center; gap:6px;">
            <strong style="font-size:11px;">${esc(q.provider)}${q.plan ? ` <span class="badge">${esc(q.plan.toUpperCase())}</span>` : ''}</strong>
            <span style="font-size:10px; color:${q.connected ? 'var(--success)' : 'var(--muted)'};">${q.connected ? '●' : '○'}${q.usd_spent_today > 0 ? ' $' + q.usd_spent_today.toFixed(3) : ''}</span>
          </div>
          ${q.windows?.length ? usageRows(q) : ''}
          ${q.window_tokens ? `<div class="muted" style="font-size:10px; margin-top:6px;">${q.window_tokens.toLocaleString()} tokens in this 5h window</div>` : ''}
          ${q.note ? `<div class="muted" style="font-size:10px; margin-top:6px; line-height:1.5;">${esc(q.note)}</div>` : ''}
        </div>`).join('')}`;
  }

  function toggleUsagePopover(ev) {
    ev?.stopPropagation();
    if (state.usageOpen) return closeUsagePopover();
    const pop = document.getElementById('usage-popover');
    renderUsagePopover();
    const r = ev?.currentTarget?.getBoundingClientRect();
    const w = 360;
    if (r) {
      const left = Math.min(Math.max(8, r.left + r.width / 2 - w / 2), innerWidth - w - 8);
      const openUp = r.top > innerHeight / 2;
      pop.style.left = left + 'px';
      pop.style.top = openUp ? '' : (r.bottom + 6) + 'px';
      pop.style.bottom = openUp ? (innerHeight - r.top + 6) + 'px' : '';
    }
    pop.classList.add('open');
    state.usageOpen = true;
    refreshQuotas();
  }
  function closeUsagePopover() {
    document.getElementById('usage-popover')?.classList.remove('open');
    state.usageOpen = false;
  }
  addEventListener('click', e => { if (state.usageOpen && !e.target.closest('#usage-popover')) closeUsagePopover(); });

  // Live countdowns synced with backend quotas: ticks every second, re-fetches immediately on expiry or window focus.
  let lastQuotaSync = 0;
  setInterval(() => {
    const now = Date.now();
    let needsRefresh = false;
    document.querySelectorAll('.cd[data-at]').forEach(el => {
      const targetMs = new Date(el.dataset.at).getTime();
      if (!Number.isNaN(targetMs) && targetMs <= now) needsRefresh = true;
      el.textContent = fmtCountdown(el.dataset.at);
    });
    if (needsRefresh && now - lastQuotaSync > 5000) {
      lastQuotaSync = now;
      refreshQuotas();
    }
  }, 1000);
  // Re-read usage once a minute and whenever the app regains focus so timers never drift.
  setInterval(() => { if (!document.hidden) { lastQuotaSync = Date.now(); refreshQuotas(); } }, 60000);
  addEventListener('focus', () => { if (Date.now() - lastQuotaSync > 10000) { lastQuotaSync = Date.now(); refreshQuotas(); } });
  document.addEventListener('visibilitychange', () => { if (!document.hidden && Date.now() - lastQuotaSync > 10000) { lastQuotaSync = Date.now(); refreshQuotas(); } });

  async function pickProjectFolder() {
    try {
      const res = await api('/api/fs/pick-folder', { method: 'POST' });
      if (!res.path) return;
      const s = activeSession();
      if (s) {
        const updated = await api(`/api/sessions/${s.id}/repo`, {
          method: 'POST', body: JSON.stringify({ repo_path: res.path })
        });
        const idx = state.sessions.findIndex(x => x.id === updated.id);
        if (idx >= 0) state.sessions[idx] = updated;
      }
      await loadFiles(res.path);
      renderAll();
      toast('Opened folder: ' + res.path);
    } catch (e) { toast('Folder error: ' + e.message); }
  }

  function renderPorts() {
    const box = document.getElementById('port-pills');
    box.innerHTML = state.ports.slice(0, 3).map(p =>
      `<button class="pill" onclick="webOpen(${jsArg(p.url)})" title="Open ${esc(p.url)} in the agent browser">● :${p.port}</button>`
    ).join('');
  }

  function renderFleet() {
    const wsBox = document.getElementById('workspace-list');
    if (wsBox) {
      wsBox.innerHTML = `
        <button class="pill" style="text-align:left; font-size:11px; border-color:${!state.activeWorkspacePath ? 'var(--primary)' : 'var(--border)'};" onclick="selectWorkspace(null)">
          ◆ ALL WORKSPACES
        </button>
        ${state.workspaces.map(w => `
          <button class="pill" style="text-align:left; font-size:11px; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; border-color:${state.activeWorkspacePath === w.path ? 'var(--primary)' : 'var(--border)'};" title="${esc(cleanPath(w.path))}" onclick="selectWorkspace(${jsArg(w.path)})">
            ▸ ${esc(w.name)}
          </button>
        `).join('')}
      `;
    }

    const fAct = document.getElementById('filter-active');
    const fArc = document.getElementById('filter-archived');
    if (fAct && fArc) {
      fAct.style.borderColor = !state.showArchived ? 'var(--primary)' : 'var(--border)';
      fArc.style.borderColor = state.showArchived ? 'var(--primary)' : 'var(--border)';
    }

    const norm = p => cleanPath(p).replace(/\\/g, '/').toLowerCase();
    const q = (state.search || '').trim().toLowerCase();
    const visible = state.sessions.filter(s => {
      if (Boolean(s.archived) !== state.showArchived) return false;
      if (state.activeWorkspacePath && norm(s.repo_path) !== norm(state.activeWorkspacePath)) return false;
      if (q) {
        if (state.searchHits && state.searchHits[s.id] !== undefined) return true;
        const said = (s.timeline || []).map(e => e.type === 'user_prompt' || e.type === 'assistant_message' ? e.text : '').join(' ');
        const hay = [s.name, driverLabel(s.driver), s.model, cleanPath(s.repo_path), said, s.group || '', s.source ? appLabel(s.source.app) + ' ' + cleanPath(s.source.project_dir) : ''].join(' ').toLowerCase();
        if (!q.split(/\s+/).every(t => hay.includes(t))) return false;
      }
      return true;
    }).sort((a, b) => new Date(b.updated_at) - new Date(a.updated_at));

    const item = s => {
      const snip = q && state.searchHits?.[s.id] ? `<div class="muted" style="font-size:10px; margin-top:3px; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">🔎 ${esc(state.searchHits[s.id])}</div>` : '';
      return `
      <div class="session-btn ${s.id === state.activeId ? 'active' : ''}" style="cursor:pointer;" onclick="selectSession('${s.id}')">
        <div style="display:flex; justify-content:space-between; align-items:center; gap:6px;">
          <strong style="overflow:hidden; text-overflow:ellipsis; white-space:nowrap;" title="${esc(s.name)}"><span class="dot ${esc(s.status)}"></span>${esc(s.name)}</strong>
          <div class="s-actions" style="display:flex; align-items:center; gap:6px; flex-shrink:0;">
            <button class="star ${s.pinned ? 'on' : ''}" onclick="togglePin('${s.id}', event)" title="${s.pinned ? 'Unpin' : 'Pin to top'}">${s.pinned ? '★' : '☆'}</button>
            <button class="pro-only" onclick="openSplit('${s.id}', event)" title="Open side by side with the current chat" style="color:var(--muted); font-size:11px;">◫</button>
            <button class="pro-only" onclick="openGroupModal('${s.id}', event)" title="Move to a custom group" style="color:var(--muted); font-size:11px;">⌗</button>
            <button onclick="toggleArchiveSession('${s.id}', event)" title="${s.archived ? 'Restore from archive' : 'Archive chat'}" style="color:var(--muted); font-size:11px;">${s.archived ? '↩' : '◫'}</button>
            <button onclick="requestDeleteSession('${s.id}', event)" title="Delete chat" style="color:var(--muted); font-size:12px;">×</button>
          </div>
        </div>
        <div class="muted" style="font-size:10px; margin-top:4px; display:flex; justify-content:space-between; gap:6px;">
          <span style="overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">${s.source && state.groupBy !== 'app' ? `<span class="src-badge" title="Imported from ${esc(appLabel(s.source.app))}">⇩ ${esc(appLabel(s.source.app))}</span> ` : s.source ? '⇩ ' : ''}${esc(driverLabel(s.driver))}${s.forked_from ? ' · ⑂' : ''}${s.group && state.groupBy !== 'custom' ? ' · ⌗' + esc(s.group) : ''}</span>
          <span>${homePill(s)} ${relTime(s.updated_at)}${s.usage.estimated_usd > 0 ? ' · $' + s.usage.estimated_usd.toFixed(3) : ''}</span>
        </div>
        ${snip}
      </div>`;
    };

    const pinned = visible.filter(s => s.pinned);
    const rest = visible.filter(s => !s.pinned);
    const box = document.getElementById('fleet-list');
    renderGroupSeg();
    const groupBy = effectiveGroupBy();
    const empty = `<div class="muted" style="font-size:11px; padding:8px;">${q ? 'No chats match “' + esc(q) + '”.' : `No ${state.showArchived ? 'archived' : 'active'} chats here.`}</div>`;
    const pinnedHtml = pinned.length ? `<div class="fleet-label"><span class="pro-only">★ PINNED</span><span class="simple-only">Pinned</span></div>${pinned.map(item).join('')}` : '';
    if (groupBy === 'recent') {
      box.innerHTML = (pinned.length ? pinnedHtml + '<div class="fleet-label">CHATS</div>' : '') + rest.map(item).join('') || empty;
    } else {
      const groups = new Map();
      for (const s of rest) {
        const g = groupKeyOf(s, groupBy);
        if (!groups.has(g.key)) groups.set(g.key, { ...g, items: [] });
        groups.get(g.key).items.push(s);
      }
      // Real groups by most recent activity; the catch-all bucket goes last.
      const ordered = [...groups.values()].sort((a, b) => (a.last - b.last) || (new Date(b.items[0].updated_at) - new Date(a.items[0].updated_at)));
      const gid = k => groupBy + ':' + k;
      box.innerHTML = pinnedHtml + ordered.map(g => {
        const closed = !q && state.collapsedGroups[gid(g.key)];
        return `<button class="fleet-group ${closed ? 'closed' : ''}" onclick="toggleGroup(${jsArg(gid(g.key))})" title="${esc(g.title)}">
            <span class="chev">▾</span><span class="gname">${esc(g.label)}</span><span>${g.items.length}</span>
          </button>
          ${closed ? '' : `<div class="fleet-group-body">${g.items.map(item).join('')}</div>`}`;
      }).join('') || empty;
    }

    document.getElementById('top-mcp-pill').textContent = `MCP:${state.mcps.filter(m => m.enabled).length}`;
    renderUsageDock();
  }

  function selectSession(id) {
    state.activeId = id;
    state.editingEntry = null;
    if (state.settingsOpen) toggleSettings();
    renderAll();
    bounceEl('timeline', 'anim-panel');
    const s = state.sessions.find(x => x.id === id);
    if (s?.timeline_lazy) ensureTimeline(s).then(() => { if (state.activeId === id) renderAll(); });
  }

  /** Imported chats arrive without their timeline; fetch it the first time one is opened. */
  async function ensureTimeline(s) {
    if (!s || !s.timeline_lazy || s._loading) return;
    s._loading = true;
    try {
      const full = await api(`/api/sessions/${s.id}`);
      const idx = state.sessions.findIndex(x => x.id === s.id);
      if (idx >= 0) state.sessions[idx] = full;
    } catch (e) { toast('Could not load chat: ' + e.message); s._loading = false; }
  }

