  /* ===== GROUPING ===== */
  const GROUP_MODES = [['recent', 'RECENT'], ['app', 'APP'], ['project', 'PROJECT'], ['custom', 'CUSTOM']];
  function renderGroupSeg() {
    const el = document.getElementById('group-seg');
    if (!el) return;
    el.innerHTML = GROUP_MODES.map(([k, l]) => `<button class="${state.groupBy === k ? 'on' : ''}" onclick="setGroupBy('${k}')">${l}</button>`).join('');
  }
  function setGroupBy(mode) { state.groupBy = mode; persistPrefs(); renderFleet(); }
  function toggleGroup(id) {
    if (state.collapsedGroups[id]) delete state.collapsedGroups[id]; else state.collapsedGroups[id] = true;
    persistPrefs(); renderFleet();
  }
  function projectOf(s) { return cleanPath((s.source && s.source.project_dir) || s.repo_path || ''); }
  /** Simple mode always lists chats by day; Pro uses the group-by the user picked. */
  function effectiveGroupBy() { return state.uiMode === 'simple' ? 'date' : state.groupBy; }
  function groupKeyOf(s, groupBy = state.groupBy) {
    if (groupBy === 'date') {
      const d = new Date(s.updated_at), now = new Date();
      const day = x => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
      const diff = Math.round((day(now) - day(d)) / 86400000);
      if (diff <= 0) return { key: 'today', label: 'Today', title: '', last: 0 };
      if (diff === 1) return { key: 'yesterday', label: 'Yesterday', title: '', last: 1 };
      if (diff < 7) return { key: 'week', label: 'This week', title: '', last: 2 };
      return { key: 'earlier', label: 'Earlier', title: '', last: 3 };
    }
    if (groupBy === 'app') {
      const a = s.source ? s.source.app : 'oxide';
      return { key: a, label: s.source ? appLabel(a) : 'OXIDE (native)', title: '', last: 0 };
    }
    if (groupBy === 'project') {
      const dir = projectOf(s);
      if (!dir || dir === '.') return { key: '', label: 'No folder', title: '', last: 1 };
      const parts = dir.split(/[\\/]+/).filter(Boolean);
      return { key: dir.toLowerCase().replace(/\\/g, '/'), label: parts.slice(-1)[0] || dir, title: dir, last: 0 };
    }
    const g = (s.group || '').trim();
    return g ? { key: g.toLowerCase(), label: g, title: '', last: 0 } : { key: '', label: 'Ungrouped', title: '', last: 1 };
  }

  function knownGroups() {
    return [...new Set(state.sessions.map(s => (s.group || '').trim()).filter(Boolean))].sort((a, b) => a.localeCompare(b));
  }
  function openGroupModal(id, ev) {
    ev?.stopPropagation();
    const s = state.sessions.find(x => x.id === id);
    if (!s) return;
    state.groupTarget = id;
    const input = document.getElementById('group-input');
    input.value = s.group || '';
    const groups = knownGroups();
    document.getElementById('group-names').innerHTML = groups.map(g => `<option value="${esc(g)}"></option>`).join('');
    document.getElementById('group-chips').innerHTML = groups.map(g => `<button class="pill" onclick="document.getElementById('group-input').value=${jsArg(g)}; saveGroup();">⌗ ${esc(g)}</button>`).join('');
    document.getElementById('group-overlay').classList.add('open');
    setTimeout(() => { input.focus(); input.select(); }, 30);
  }
  function closeGroupModal() { document.getElementById('group-overlay').classList.remove('open'); state.groupTarget = null; }
  async function saveGroup() {
    const id = state.groupTarget;
    if (!id) return;
    const group = document.getElementById('group-input').value.trim();
    try {
      const updated = await api(`/api/sessions/${id}/group`, { method: 'POST', body: JSON.stringify({ group: group || null }) });
      const idx = state.sessions.findIndex(s => s.id === id);
      if (idx >= 0) state.sessions[idx] = { ...updated, timeline_lazy: false };
      closeGroupModal();
      if (group && state.groupBy === 'recent') state.groupBy = 'custom';
      persistPrefs();
      renderFleet();
      toast(group ? `Moved to ⌗ ${group}` : 'Removed from group');
    } catch (e) { toast('Group error: ' + e.message); }
  }

  /* ===== IMPORT ===== */
  async function openImport() {
    document.getElementById('import-overlay').classList.add('open');
    state.importSel = new Set();
    state.importScan = null;
    renderImport();
    try {
      state.importScan = await api('/api/import/scan');
    } catch (e) {
      state.importScan = [];
      toast('Scan failed: ' + e.message);
    }
    renderImport();
  }
  function closeImport() { document.getElementById('import-overlay').classList.remove('open'); }
  const impKey = c => c.app + '\u0001' + c.external_id;
  function importShown() {
    const q = (state.importFilter || '').trim().toLowerCase();
    return (state.importScan || []).filter(c =>
      (state.importApp === 'all' || c.app === state.importApp) &&
      (!q || q.split(/\s+/).every(t => (c.title + ' ' + cleanPath(c.project_dir) + ' ' + appLabel(c.app)).toLowerCase().includes(t))));
  }
  function renderImport() {
    const list = document.getElementById('imp-list');
    const apps = document.getElementById('imp-apps');
    const scan = state.importScan;
    if (!scan) {
      apps.innerHTML = '';
      list.innerHTML = `<div class="muted" style="padding:24px; text-align:center; line-height:1.8;"><span class="live-braille" style="color:var(--primary);">⠋</span> Scanning Claude Code, Codex, Antigravity, Gemini CLI and OpenCode…<br><span style="font-size:10px;">The first scan reads every saved chat and can take a few seconds.</span></div>`;
      document.getElementById('imp-count').textContent = '';
      return;
    }
    const counts = {};
    scan.forEach(c => counts[c.app] = (counts[c.app] || 0) + 1);
    apps.innerHTML = [['all', 'ALL', scan.length], ...Object.keys(APP_LABEL).filter(a => counts[a]).map(a => [a, appLabel(a).toUpperCase(), counts[a]])]
      .map(([k, l, n]) => `<button class="pill ${state.importApp === k ? 'pill-primary' : ''}" onclick="state.importApp='${k}'; renderImport();">${esc(l)} <span class="muted">${n}</span></button>`).join('')
      + (Object.keys(APP_LABEL).some(a => !counts[a]) ? `<span class="muted" style="font-size:10px; align-self:center;" title="Nothing found on this PC for: ${esc(Object.keys(APP_LABEL).filter(a => !counts[a]).map(appLabel).join(', '))}">· none from ${Object.keys(APP_LABEL).filter(a => !counts[a]).map(appLabel).join(', ')}</span>` : '');
    const shown = importShown();
    if (!shown.length) {
      list.innerHTML = `<div class="muted" style="padding:24px; text-align:center;">${scan.length ? 'Nothing matches this filter.' : 'No chats from supported apps were found on this PC.'}</div>`;
    } else {
      const byProj = new Map();
      for (const c of shown) {
        const k = cleanPath(c.project_dir) || '(no folder)';
        if (!byProj.has(k)) byProj.set(k, []);
        byProj.get(k).push(c);
      }
      list.innerHTML = [...byProj.entries()].map(([proj, items]) => `
        <div class="imp-proj" title="${esc(proj)}">▸ ${esc(proj)} · ${items.length}</div>
        ${items.map(c => {
          const k = impKey(c);
          const status = c.imported_as ? (c.stale ? '<span class="pill" style="color:var(--warn,#f5a524); padding:0 4px; font-size:9px;">NEW TURNS</span>' : '<span class="muted" style="font-size:9px;">IMPORTED</span>') : '';
          return `<label class="imp-row">
            <input type="checkbox" ${state.importSel.has(k) ? 'checked' : ''} onchange="toggleImportSel(${jsArg(k)}, this.checked)" />
            <span class="t" title="${esc(c.title)}">${esc(c.title)}</span>
            <span class="src-badge">${esc(appLabel(c.app))}</span>
            <span class="muted" style="font-size:10px;">${c.messages} msg · ${relTime(c.updated_at)}</span>
            <span style="min-width:62px; text-align:right;">${status}</span>
          </label>`;
        }).join('')}`).join('');
    }
    const fresh = scan.filter(c => !c.imported_as || c.stale).length;
    document.getElementById('imp-count').textContent = `${state.importSel.size} selected · ${fresh} new or changed`;
    document.getElementById('imp-go').disabled = !state.importSel.size || state.importBusy;
  }
  function toggleImportSel(k, on) {
    if (on) state.importSel.add(k); else state.importSel.delete(k);
    renderImport();
  }
  function importSelectShown(on) {
    for (const c of importShown()) { const k = impKey(c); if (on) state.importSel.add(k); else state.importSel.delete(k); }
    renderImport();
  }
  async function runImport(all) {
    if (state.importBusy) return;
    const items = all ? [] : (state.importScan || []).filter(c => state.importSel.has(impKey(c))).map(c => ({ app: c.app, external_id: c.external_id }));
    if (!all && !items.length) return;
    state.importBusy = true;
    const btn = document.getElementById('imp-go');
    btn.textContent = 'IMPORTING…';
    try {
      const r = await api('/api/import', { method: 'POST', body: JSON.stringify({ items, all }) });
      state.sessions = await api('/api/sessions');
      state.sessions.sort((a, b) => new Date(b.updated_at) - new Date(a.updated_at));
      if (state.groupBy === 'recent') state.groupBy = 'app';
      persistPrefs();
      closeImport();
      renderAll();
      toast(`Imported ${r.created} new · updated ${r.updated} · ${r.unchanged} unchanged${r.failed.length ? ' · ' + r.failed.length + ' failed' : ''}`);
    } catch (e) {
      toast('Import failed: ' + e.message);
    } finally {
      state.importBusy = false;
      btn.textContent = 'IMPORT SELECTED';
    }
  }

  function renderHeader() {
    const s = activeSession();
    const hdr = document.getElementById('session-header');
    const leftBtn = `<button class="rail-btn" onclick="toggleRail('left')" title="Toggle chat list (Ctrl+B)">${state.leftCollapsed ? '»' : '«'}</button>`;
    const rightBtn = `<button class="rail-btn" onclick="toggleRail('right')" title="${state.uiMode === 'simple' ? 'Open the inspector (switches to Pro)' : 'Toggle inspector (Ctrl+Alt+B)'}">${state.uiMode === 'pro' && !state.rightCollapsed ? '»' : '«'}</button>`;
    if (!s) { hdr.innerHTML = `<div class="row">${leftBtn}<span class="muted">No session</span></div>`; return; }
    hdr.innerHTML = `
      <div class="row" style="min-width:0;">
        ${leftBtn}
        ${assistantChip(s)}
        <strong style="overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">${esc(s.name)}</strong>
        <span class="badge drv" title="Agent and model">${esc(driverLabel(s.driver))}${s.model ? ' · ' + esc(s.model) : ''}</span>
        ${s.source ? `<span class="src-badge" title="Imported from ${esc(appLabel(s.source.app))} · ${esc(cleanPath(s.source.path))}">⇩ ${esc(appLabel(s.source.app))}</span>` : ''}
        ${homePill(s)}
        ${syncOn() ? (homeOf(s) === 'pc'
          ? `<button class="act" onclick="moveHome('${s.id}', 'server')" title="Run this chat on the always-on server from now on">CONTINUE ON SERVER</button>`
          : `<button class="act" onclick="moveHome('${s.id}', 'pc')" title="Run this chat on this PC from now on">CONTINUE ON PC</button>`) : ''}
        ${s.status === 'thinking' || s.status === 'running' ? '<span class="pill pill-primary blink pro-only">● THINKING</span><span class="working-chip simple-only">Working…</span>' : ''}
      </div>
      <div class="row muted" style="font-size:11px;">
        <span class="pro-only" title="Git branch label">${esc(s.branch)}</span>
        ${s.timeline.length ? `<button class="act" onclick="saveChatAsAssistant()" title="Turn this chat's setup into a reusable assistant">☆ <span class="cap">Save as assistant</span></button>` : ''}
        <span class="pro-only">${(s.usage.input_tokens + s.usage.output_tokens).toLocaleString()} tok</span>
        ${rightBtn}
      </div>
    `;
    document.getElementById('driver-select').value = s.driver;
    renderModelPicker();
    const gateName = { ask: 'Ask first', auto_edit: 'Auto-edit', full_auto: 'Full auto' }[s.autonomy] || s.autonomy;
    document.getElementById('autonomy-btn').innerHTML = `<span class="pro-only">GATE: ${esc(s.autonomy.toUpperCase())}</span><span class="simple-only">Permissions: ${esc(gateName)}</span>`;
    document.getElementById('stop-btn').style.display = s.status === 'thinking' || s.status === 'running' ? 'inline-block' : 'none';
    renderUsagePill();
  }

  function renderTasks() {
    const s = activeSession();
    const strip = document.getElementById('task-strip');
    if (!s || !s.tasks.length) { strip.style.display = 'none'; return; }
    strip.style.display = 'block';
    const done = s.tasks.filter(t => t.status === 'done').length;
    const total = s.tasks.length;
    const bar = '[' + '█'.repeat(Math.round((done / total) * 8)) + '░'.repeat(8 - Math.round((done / total) * 8)) + ']';
    const folded = !!state.planFolded;
    strip.innerHTML = `
      <div style="display:flex; justify-content:space-between; cursor:pointer;" onclick="state.planFolded=!state.planFolded; renderTasks();" title="${folded ? 'Show the plan' : 'Fold the plan'}">
        <span><strong style="color:var(--primary);">${bar}</strong> <span class="cap">Step</span> ${Math.min(done + 1, total)}/${total}</span>
        <span class="muted">${done}/${total} <span class="cap">done</span> ${folded ? '▸' : '▾'}</span>
      </div>
      <div class="task-grid" style="${folded ? 'display:none;' : ''}">
        ${s.tasks.map(t => `
          <div style="color:${t.status === 'done' ? 'var(--muted)' : 'var(--fg)'}; text-decoration:${t.status === 'done' ? 'line-through' : 'none'};">
            ${t.status === 'done' ? '[x]' : t.status === 'in_progress' ? '[>]' : '[ ]'} ${esc(t.title)}
          </div>
        `).join('')}
      </div>
    `;
  }

  // Ids already on screen per session, so only genuinely new entries animate in.
  const seenEntries = {};
  let lastRenderedSession = null;
  // Text behind each COPY button, keyed by entry id / code block index.
  const COPY_STORE = new Map();

  function entryKey(item) { return item.id || item.request?.gate_id || ''; }

  function errorSummary(text) {
    const lines = String(text || '').split(/\r?\n/).map(l => l.trim()).filter(Boolean);
    const hit = [...lines].reverse().find(l => /\b(error|failed|fatal|denied|not found|unauthorized|quota|rate.?limit)\b/i.test(l) && !/^warning/i.test(l));
    const pick = hit || lines[0] || 'Unknown error';
    return pick.length > 160 ? pick.slice(0, 157) + '…' : pick;
  }

  function lastUserTurnBefore(timeline, idx) {
    for (let i = idx; i >= 0; i--) if (timeline[i].type === 'user_prompt') return timeline[i].turn;
    return null;
  }

  function renderTimeline() {
    const s = activeSession();
    const el = document.getElementById('timeline');
    previewOnChatChange();
    for (const k of [...COPY_STORE.keys()]) if (k.startsWith('code:')) COPY_STORE.delete(k);
    codeBlockSeq = 0;
    if (s && s.timeline_lazy) {
      el.innerHTML = `<div class="muted mono" style="margin:auto;"><span class="live-braille" style="color:var(--primary);">⠋</span> Loading ${s.timeline_len || ''} entries…</div>`;
      lastRenderedSession = null;
      return;
    }
    if (!s || !s.timeline.length) {
      el.innerHTML = renderHome(s);
      lastRenderedSession = s?.id || null;
      return;
    }

    const switched = lastRenderedSession !== s.id;
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 120;
    const seen = seenEntries[s.id] || (seenEntries[s.id] = new Set());
    const busy = s.status === 'thinking' || s.status === 'running';
    const anim = key => {
      const fresh = !switched && key && !seen.has(key);
      if (key) seen.add(key);
      return fresh ? 'anim-in' : '';
    };

    const banner = s.source ? `<div class="import-banner mono muted">
        ⇩ Imported from <strong style="color:var(--fg);">${esc(appLabel(s.source.app))}</strong>${s.source.project_dir ? ' · ' + esc(cleanPath(s.source.project_dir)) : ''} · ${s.source.entries} entries.
        Continue anywhere: pick any driver below and send — the recent history goes along as context.
        <button class="pill" style="padding:0 6px; font-size:10px;" onclick="reimportActive()" title="Pull in turns added in ${esc(appLabel(s.source.app))} since the import">↻ RE-SYNC</button>
      </div>` : '';
    // A line where the chat moved between the PC and the server (prompts carry `origin`).
    const movedBefore = new Map();
    let lastOrigin = null;
    s.timeline.forEach((item, idx) => {
      if (item.type !== 'user_prompt' || !item.origin) return;
      if (lastOrigin && lastOrigin !== item.origin) movedBefore.set(idx, `<div class="moved-divider mono">CONTINUED ON ${item.origin === 'pc' ? 'PC' : 'SERVER'}</div>`);
      lastOrigin = item.origin;
    });
    const entryHtmlAt = (item, idx) => {
      const key = entryKey(item);
      if (item.type === 'user_prompt') {
        COPY_STORE.set(key, item.text);
        const atts = (item.attachments || []).map(p => `<button class="pill" style="margin-top:4px;" onclick="previewFile(${jsArg(p)})">◈ ${esc(p.split(/[\\/]/).pop())}</button>`).join(' ');
        if (state.editingEntry === key) {
          return `<div class="msg" style="padding-left:12px; border-left:2px solid var(--primary);">
            <div class="mono muted" style="font-size:11px; margin-bottom:4px;">EDIT TURN #${item.turn} · re-runs on ${esc(driverLabel(s.driver))}</div>
            <textarea id="edit-${key}" class="edit-box" onkeydown="if(event.key==='Enter'&&(event.ctrlKey||event.metaKey)){event.preventDefault();submitEdit(${item.turn}, '${key}');} if(event.key==='Escape'){state.editingEntry=null; renderTimeline();}">${esc(item.text)}</textarea>
            <div class="row" style="gap:6px; margin-top:6px;">
              <button class="pill pill-primary" onclick="submitEdit(${item.turn}, '${key}')">SAVE & RUN ↵</button>
              <button class="pill" onclick="state.editingEntry=null; renderTimeline();">CANCEL</button>
              <span class="muted mono" style="font-size:10px;">Ctrl+Enter to run · drops later turns</span>
            </div>
          </div>`;
        }
        return `<div class="msg msg-user ${anim(key)}" style="padding-left:12px; border-left:2px solid var(--primary);">
          <div class="mono muted pro-only" style="font-size:11px; margin-bottom:4px;">YOU // TURN #${item.turn}</div>
          <div style="white-space:pre-wrap; word-break:break-word;">${esc(item.text)}</div>
          ${atts ? `<div class="row" style="gap:4px; flex-wrap:wrap; margin-top:4px;">${atts}</div>` : ''}
          <div class="msg-actions">
            <button class="act" onclick="copyEntry('${key}', this)"><span class="cap">Copy</span></button>
            ${busy ? '' : `<button class="act" onclick="startEdit('${key}')" title="Edit this prompt and run it again">✎ <span class="cap">Edit</span></button>
            <button class="act" onclick="retryTurn(${item.turn})" title="Run this prompt again on ${esc(driverLabel(s.driver))}">↻ <span class="cap">Retry</span></button>`}
          </div>
        </div>`;
      }
      if (item.type === 'thinking') {
        return `<details class="box ${anim(key)}" style="padding:8px 10px; font-size:12px;">
          <summary class="mono muted" style="cursor:pointer;">◇ <span class="pro-only">REASONING TRACE</span><span class="simple-only">Thinking</span> (${(item.duration_ms / 1000).toFixed(1)}s)</summary>
          <div class="muted" style="margin-top:6px; padding-top:6px; border-top:1px var(--border-style) var(--border); white-space:pre-wrap;">${esc(item.summary)}</div>
        </details>`;
      }
      if (item.type === 'tool_call' && item.tool_name === 'driver_error') {
        const full = [item.detail, item.output].filter(Boolean).join('\n');
        COPY_STORE.set(key, full);
        const drv = (String(item.detail).match(/driver error \(([^)]+)\)/) || [])[1];
        const turn = lastUserTurnBefore(s.timeline, idx);
        return `<details class="box err-card ${anim(key)}" style="padding:8px 10px; font-size:12px;">
          <summary class="mono">
            <strong style="color:var(--error); flex-shrink:0;">✕ ${esc(drv ? drv.replace(/\s*\(.*$/, '').toUpperCase() : 'DRIVER')} FAILED</strong>
            <span class="muted" style="overflow:hidden; text-overflow:ellipsis; white-space:nowrap; min-width:0;">${esc(errorSummary(full))}</span>
            <span class="muted" style="margin-left:auto; flex-shrink:0;">details ▾</span>
          </summary>
          <pre class="mono muted">${esc(full)}</pre>
          <div class="row" style="gap:4px; margin-top:6px;">
            <button class="act" onclick="copyEntry('${key}', this)">COPY ERROR</button>
            ${turn && !busy ? `<button class="act" onclick="retryTurn(${turn})">↻ RETRY TURN #${turn}</button>` : ''}
          </div>
        </details>`;
      }
      if (item.type === 'tool_call') {
        const long = (item.output || '').length > 600;
        return `<details class="box ${anim(key)}" style="padding:8px 10px; font-size:12px;" ${long ? '' : ''}>
          <summary class="mono" style="cursor:pointer; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;"><span style="color:${item.ok === false ? 'var(--error)' : 'var(--primary)'}; font-weight:700;">${item.ok === false ? '✕' : '▸'} ${esc(item.tool_name)}</span> <span class="muted">${esc(item.detail)}</span></summary>
          ${item.output ? `<pre class="mono muted" style="margin-top:6px; white-space:pre-wrap; word-break:break-word; max-height:320px; overflow:auto;">${esc(item.output)}</pre>` : `<div class="mono muted" style="margin-top:6px; font-size:11px; white-space:pre-wrap; word-break:break-word;">${esc(item.detail)}${s.source ? ' · output not imported' : ''}</div>`}
        </details>`;
      }
      if (item.type === 'assistant_message') {
        COPY_STORE.set(key, item.text);
        const importedTurn = !item.driver && s.source && idx < (s.source.entries || 0);
        const drv = item.driver ? driverLabel(item.driver) : importedTurn ? appLabel(s.source.app).toUpperCase() : null;
        return `<div class="msg msg-bot box surface ${anim(key)}" style="padding:12px;">
          <div class="mono muted" style="font-size:11px; display:flex; justify-content:space-between; align-items:center; gap:8px; margin-bottom:6px;">
            <span class="row" style="gap:6px; min-width:0;">
              ${drv ? `<span class="badge drv">${esc(drv)}</span>${item.model ? `<span class="badge" title="model">${esc(item.model)}</span>` : ''}`
                    : `<span class="badge" title="Recorded before OXIDE stored the driver per reply">EARLIER REPLY</span>`}
            </span>
            <span class="muted" title="${esc(new Date(item.created_at).toLocaleString())}">${esc(new Date(item.created_at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }))}</span>
          </div>
          <div class="md" style="line-height:1.6;">${renderMd(item.text)}</div>
          ${fileChips(turnFilePaths(s.timeline, idx))}
          <div class="msg-actions">
            <button class="act" onclick="copyEntry('${key}', this)"><span class="cap">Copy</span></button>
            <button class="act" onclick="forkAt('${key}')" title="New chat with the history up to here">⑂ <span class="cap">Fork</span></button>
            ${!busy && item.turn ? `<button class="act" onclick="retryTurn(${item.turn})" title="Regenerate on ${esc(driverLabel(s.driver))}">↻ <span class="cap">Retry</span></button>` : ''}
            ${item.checkpoint_id ? `<button class="act pro-only" onclick="rewindTo('${item.checkpoint_id}')" title="Go back to this reply: later messages are dropped and files are restored to how they were then">↺ REWIND</button>` : ''}
          </div>
        </div>`;
      }
      if (item.type === 'gate' && item.request) {
        const g = item.request;
        if (!g.resolved) {
          return `<div class="box surface anim-in pulse-glow mono" style="padding:12px; border-color:var(--warning); display:flex; flex-direction:column; gap:8px;">
            <div style="display:flex; justify-content:space-between; font-size:11px;">
              <strong style="color:var(--warning);">◆ <span class="pro-only">EXECUTION GATE · ${esc(String(g.kind).toUpperCase())}</span><span class="simple-only">Needs your OK · ${esc(String(g.kind).replace(/_/g, ' '))}</span></strong>
              <span class="muted pro-only">ACTION REQUIRED</span>
            </div>
            <div style="padding:8px; background:var(--bg); border:1px var(--border-style) var(--border); font-size:11px; word-break:break-word;">${esc(g.summary)}</div>
            <div class="row" style="gap:6px;">
              <button class="pill pill-primary" onclick="resolveGate('${g.gate_id}', 'approve_once')">[Y] APPROVE ONCE</button>
              <button class="pill" onclick="resolveGate('${g.gate_id}', 'approve_session')">[A] ALLOW SESSION</button>
              <button class="pill pill-danger" onclick="resolveGate('${g.gate_id}', 'deny')">[N] DENY</button>
            </div>
          </div>`;
        }
        return `<div class="box mono ${anim(key)}" style="padding:8px 10px; font-size:11px; display:flex; justify-content:space-between; gap:8px;">
          <span class="muted" style="overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">${esc(g.summary)}</span>
          <strong style="color:${g.resolved === 'deny' ? 'var(--error)' : 'var(--success)'};">[${esc(String(g.resolved).toUpperCase())}]</strong>
        </div>`;
      }
      return '';
    };
    el.innerHTML = banner + s.timeline.map((item, idx) => (movedBefore.get(idx) || '') + entryHtmlAt(item, idx)).join('') + (state.streamBuffers[s.id] ? `
      <div class="box surface pulse-glow" style="border-color:var(--primary); padding:12px;">
        <div class="mono muted" style="font-size:11px; margin-bottom:6px; display:flex; justify-content:space-between;">
          <span><span class="live-braille" style="color:var(--primary);">⠋</span> <strong style="color:var(--primary);">STREAMING</strong> · ${esc(driverLabel(s.driver))}</span>
          <span class="live-timer">${liveElapsed.toFixed(1)}s</span>
        </div>
        <div class="md" style="line-height:1.6;">${renderMd(state.streamBuffers[s.id])}<span class="caret"></span></div>
      </div>` : '') + (busy && !state.streamBuffers[s.id] ? `
      <div class="box surface pulse-glow" style="border-color:var(--primary); overflow:hidden;">
        <div class="scan-track"><div class="scan-bar"></div></div>
        <div style="padding:10px;" class="mono">
          <div style="display:flex; justify-content:space-between; align-items:center;">
            <strong style="color:var(--primary);"><span class="live-braille">⠋</span> <span class="shimmer">${esc(driverLabel(s.driver))} IS WORKING…</span></strong>
            <span class="muted live-timer">${liveElapsed.toFixed(1)}s</span>
          </div>
          ${s.thinking_text ? `<div class="muted" style="margin-top:4px;">${esc(s.thinking_text)}</div>` : ''}
          <div class="muted" style="margin-top:6px; font-size:10px;">Esc to stop</div>
        </div>
      </div>` : '');

    if (switched || nearBottom) {
      el.style.scrollBehavior = switched ? 'auto' : '';
      el.scrollTop = el.scrollHeight;
      el.style.scrollBehavior = '';
    }
    if (switched) s.timeline.forEach(it => seen.add(entryKey(it)));
    lastRenderedSession = s.id;
    // Code-block copy ids are renumbered on every main render; keep the split pane's in step.
    if (state.splitId) renderSplitBody();
    renderMermaidIn(el);
  }

  /* ===== SPLIT VIEW ===== */
  function openSplit(id, ev) {
    ev?.stopPropagation();
    if (id === state.activeId) { toast('That chat is already on the left — pick another one for the right side'); return; }
    if (state.uiMode === 'simple') setUiMode('pro');
    // Two chats need the room: fold the inspector away on smaller screens (restored on close).
    if (!state.splitId && innerWidth < 1700 && !state.rightCollapsed) { state.rightCollapsed = true; state._splitFoldedRight = true; applyLayout(); }
    state.splitId = id;
    const s = state.sessions.find(x => x.id === id);
    if (s?.timeline_lazy) ensureTimeline(s).then(renderSplit);
    renderSplit();
    document.getElementById('split-input')?.focus();
  }
  function closeSplit() {
    state.splitId = null; renderSplit();
    if (state._splitFoldedRight) { state._splitFoldedRight = false; state.rightCollapsed = false; applyLayout(); }
  }
  function swapSplit() {
    const left = state.activeId, right = state.splitId;
    if (!right) return;
    state.splitId = left;
    selectSession(right);
    renderSplit();
  }

  const RACE_DRIVERS = ['claude_cli', 'codex_cli', 'antigravity_cli', 'gemini_cli', 'open_code_cli', 'groq_api', 'local_server', 'open_ai_compatible', 'mock'];

  function toggleRaceMode(force) {
    state.race.open = typeof force === 'boolean' ? force : !state.race.open;
    if (state.race.open) {
      state.splitId = null;
      if (!state._splitFoldedRight && innerWidth < 1700 && !state.rightCollapsed && state.uiMode === 'pro') {
        state.rightCollapsed = true; state._splitFoldedRight = true; applyLayout();
      }
    } else if (state._splitFoldedRight) {
      state._splitFoldedRight = false; state.rightCollapsed = false; applyLayout();
    }
    document.getElementById('race-btn')?.classList.toggle('pill-primary', state.race.open);
    renderSplit();
  }

  function toggleRaceDriver(drv) {
    const list = state.race.drivers;
    const idx = list.indexOf(drv);
    if (idx >= 0) {
      if (list.length <= 2) { toast('Pick at least 2 drivers to race'); return; }
      list.splice(idx, 1);
    } else {
      if (list.length >= 4) { toast('Maximum 4 drivers per race'); return; }
      list.push(drv);
    }
    renderSplit();
  }

  async function startRace() {
    const s = activeSession();
    if (!s) return;
    const mainInp = document.getElementById('prompt-input');
    const raceInp = document.getElementById('race-prompt-in');
    const text = (raceInp?.value || mainInp?.value || '').trim();
    if (!text) { toast('Enter a prompt to race'); (raceInp || mainInp)?.focus(); return; }
    if (state.race.drivers.length < 2 || state.race.drivers.length > 4) { toast('Select 2–4 drivers'); return; }
    state.race.open = true;
    state.race.running = true;
    state.race.prompt = text;
    state.race.results = [];
    if (mainInp) mainInp.value = '';
    renderSplit();
    try {
      const res = await api(`/api/sessions/${s.id}/race`, {
        method: 'POST',
        body: JSON.stringify({ text, drivers: state.race.drivers, models: [] })
      });
      state.race.results = res.results || [];
      state.race.prompt = res.prompt || text;
    } catch (e) {
      toast('Race error: ' + e.message);
    } finally {
      state.race.running = false;
      renderSplit();
    }
  }

  async function resolveRace(mode, winnerIdx) {
    const s = activeSession();
    if (!s || !state.race.results.length) return;
    if (mode === 'merge') { state.race.merging = true; renderSplit(); }
    try {
      const payload = {
        prompt: state.race.prompt,
        mode,
        winner_index: mode === 'pick' ? winnerIdx : null,
        judge_driver: mode === 'merge' ? state.race.judgeDriver : null,
        judge_model: null,
        results: state.race.results
      };
      const updated = await api(`/api/sessions/${s.id}/race/resolve`, { method: 'POST', body: JSON.stringify(payload) });
      const idx = state.sessions.findIndex(x => x.id === updated.id);
      if (idx >= 0) state.sessions[idx] = updated;
      state.race.results = [];
      state.race.prompt = '';
      state.race.open = false;
      document.getElementById('race-btn')?.classList.remove('pill-primary');
      if (state._splitFoldedRight) { state._splitFoldedRight = false; state.rightCollapsed = false; applyLayout(); }
      renderAll();
      toast(mode === 'pick' ? 'Winner committed — continue chatting!' : 'Judge merged answers into chat!');
    } catch (e) {
      toast('Resolve error: ' + e.message);
    } finally {
      state.race.merging = false;
      renderSplit();
    }
  }

  async function runPlannerWorkers() {
    const s = activeSession();
    if (!s) return;
    const goal = document.getElementById('plan-goal-in')?.value.trim();
    const workerDriver = document.getElementById('plan-worker-drv')?.value || 'groq_api';
    if (!goal) { toast('Enter a goal for the planner'); return; }
    const btn = document.getElementById('plan-run-btn');
    if (btn) { btn.disabled = true; btn.textContent = 'RUNNING…'; }
    try {
      const res = await api(`/api/sessions/${s.id}/plan-run`, {
        method: 'POST',
        body: JSON.stringify({ goal, worker_driver: workerDriver, max_workers: 3 })
      });
      const fresh = await api(`/api/sessions/${s.id}`);
      const idx = state.sessions.findIndex(x => x.id === fresh.id);
      if (idx >= 0) state.sessions[idx] = fresh;
      await loadGitDiff(s.repo_path);
      renderAll();
      toast(`Plan finished: ${(res.tasks || []).length} workers (${(res.tasks || []).filter(t => t.merged).length} merged)`);
      if (res.combined_diff) setInspector('diff');
    } catch (e) {
      toast('Plan error: ' + e.message);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = 'RUN PLAN'; }
    }
  }

  let searchTimer = null;
  function onFleetSearch(val) {
    state.search = val;
    const q = (val || '').trim();
    if (!q) {
      state.searchHits = {};
      clearTimeout(searchTimer);
      renderFleet();
      return;
    }
    renderFleet();
    clearTimeout(searchTimer);
    searchTimer = setTimeout(async () => {
      try {
        const hits = await api('/api/sessions/search?q=' + encodeURIComponent(q) + '&limit=40');
        const map = {};
        for (const h of hits || []) map[h.session_id] = h.snippet || '';
        if ((state.search || '').trim() === q) {
          state.searchHits = map;
          renderFleet();
        }
      } catch {}
    }, 180);
  }

  async function applyDiffHunk(idx, accept) {
    const h = (state.gitDiff?.hunks || [])[idx];
    if (!h) return;
    try {
      await api('/api/git/hunk', {
        method: 'POST',
        body: JSON.stringify({ path: state.fsDir || '.', patch: h.patch, accept })
      });
      await loadGitDiff(state.fsDir);
      renderInspector();
      toast(accept ? `Staged hunk in ${h.file}` : `Reverted hunk in ${h.file}`);
    } catch (e) { toast('Hunk error: ' + e.message); }
  }

  async function toggleAutostart(enabled) {
    try {
      state.autostart = await api('/api/settings/autostart', { method: 'PUT', body: JSON.stringify({ enabled }) });
      toast(enabled ? 'OXIDE will start with Windows' : 'Removed from Windows startup');
    } catch (e) { toast('Startup setting error: ' + e.message); renderSettings(); }
  }

  async function addSchedule() {
    const name = document.getElementById('sch-name')?.value.trim();
    const schedule = document.getElementById('sch-cron')?.value.trim() || 'daily 09:00';
    const driver = document.getElementById('sch-drv')?.value || 'auto';
    const prompt = document.getElementById('sch-prompt')?.value.trim();
    if (!name || !prompt) { toast('Name and prompt are required'); return; }
    const home = syncOn() ? (document.getElementById('sch-home')?.value || 'server') : null;
    const here = state.peer?.role === 'server' ? 'server' : 'pc';
    try {
      await api('/api/schedules', {
        method: 'POST',
        body: JSON.stringify({
          id: '00000000-0000-0000-0000-000000000000',
          name,
          schedule,
          prompt,
          // A task on the other machine starts in that machine's default folder.
          repo_path: !home || home === here ? (state.activeWorkspacePath || state.fsDir || '.') : '',
          driver,
          enabled: true,
          tz: Intl.DateTimeFormat().resolvedOptions().timeZone,
          ...(home ? { home } : {})
        })
      });
      state.schedules = await api('/api/schedules');
      renderSettings();
      toast('Saved scheduled agent: ' + name);
    } catch (e) { toast('Schedule error: ' + e.message); }
  }

  async function deleteSchedule(id) {
    try {
      await api('/api/schedules/' + id, { method: 'DELETE' });
      state.schedules = state.schedules.filter(x => x.id !== id);
      renderSettings();
      toast('Deleted scheduled agent');
    } catch (e) { toast('Delete error: ' + e.message); }
  }

  async function runScheduleNow(id) {
    try {
      const r = await api('/api/schedules/' + id + '/run', { method: 'POST' });
      toast(r?.status === 'forwarded' ? 'Started on the other machine; the result opens as a [SCHED] chat' : 'Started; the result opens as a [SCHED] chat');
    } catch (e) { toast('Run error: ' + e.message); }
  }

  async function moveSchedule(id, to) {
    try {
      await api('/api/schedules/' + id + '/home', { method: 'POST', body: JSON.stringify({ to }) });
      state.schedules = await api('/api/schedules');
      renderSettings();
      toast('Now runs on the ' + (to === 'pc' ? 'PC' : 'server'));
    } catch (e) { toast('Move error: ' + e.message); }
  }

  /** Whether the machine `h` can be reached right now (this one always can). */
  function machineUp(h) {
    const here = state.peer?.role === 'server' ? 'server' : 'pc';
    if (h === here) return true;
    return here === 'server' ? !!state.peer?.pc_online : !!state.peer?.connected;
  }

  function scheduleRow(sc) {
    const h = homeOf(sc);
    const other = h === 'pc' ? 'server' : 'pc';
    const otherName = other === 'pc' ? 'PC' : 'SERVER';
    const last = sc.last_run_at ? 'ran ' + new Date(sc.last_run_at).toLocaleString() : 'not run yet';
    return `
            <div class="box" style="padding:8px 10px; display:flex; justify-content:space-between; align-items:center; gap:8px; font-size:11px;">
              <div style="min-width:0;">
                ${syncOn() ? homePill(sc) : ''}<strong>${esc(sc.name)}</strong> <span class="badge">${esc(sc.schedule)}</span> <span class="muted">${esc(driverLabel(sc.driver))}</span>
                ${sc.running ? '<span class="badge">RUNNING</span>' : ''}
                <div class="muted" style="font-size:10px; margin-top:3px; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">${esc(sc.prompt)}</div>
                <div class="muted" style="font-size:10px; margin-top:2px;">${esc(last)}${sc.tz ? ' · ' + esc(sc.tz) : ''}${sc.last_summary ? ' · ' + esc(sc.last_summary) : ''}</div>
              </div>
              <span class="row" style="gap:4px; flex-shrink:0;">
                <button class="act" onclick="runScheduleNow('${sc.id}')" ${sc.running ? 'disabled' : ''}>▶ RUN</button>
                ${syncOn() ? `<button class="act" onclick="moveSchedule('${sc.id}', '${other}')" ${machineUp(other) && !sc.running ? '' : 'disabled'} title="${machineUp(other) ? '' : otherName + ' is offline'}">→ ${otherName}</button>` : ''}
                <button class="act" onclick="deleteSchedule('${sc.id}')">×</button>
              </span>
            </div>`;
  }

  async function refreshPcWindows() {
    try {
      const [st, wins] = await Promise.all([api('/api/pc-control'), api('/api/pc-control/windows')]);
      state.pcLockedApp = st?.locked_app || null;
      state.pcWindows = wins || [];
      if (state.settingsOpen && state.settingsTab === 'mcp') renderSettings();
    } catch (e) { toast('Window list error: ' + e.message); }
  }

  async function setPcWindowLock(app) {
    try {
      const res = await api('/api/pc-control/lock', { method: 'POST', body: JSON.stringify({ app: app || null }) });
      state.pcLockedApp = res?.locked_app || null;
      renderSettings();
      toast(state.pcLockedApp ? `PC control locked to: ${state.pcLockedApp}` : 'PC control unlocked (any window)');
    } catch (e) { toast('Lock error: ' + e.message); }
  }

  async function addMcpServer() {
    const name = document.getElementById('mcp-name')?.value.trim();
    const transport = document.getElementById('mcp-transport')?.value || 'stdio';
    const endpoint = document.getElementById('mcp-endpoint')?.value.trim();
    const argsRaw = document.getElementById('mcp-args')?.value.trim() || '';
    if (!name || !endpoint) { toast('Name and endpoint/command are required'); return; }
    const id = name.toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-|-$/g, '') || ('mcp-' + Date.now());
    const args = argsRaw ? argsRaw.split(/\s+/).filter(Boolean) : [];
    try {
      state.mcps = await api('/api/mcps', {
        method: 'POST',
        body: JSON.stringify({ id, name, transport, endpoint, args, enabled: true, description: `External ${transport.toUpperCase()} MCP server`, tool_count: 0 })
      });
      renderSettings();
      toast('Added MCP server: ' + name);
    } catch (e) { toast('MCP error: ' + e.message); }
  }

  async function probeMcpServer(id) {
    toast('Probing MCP server…');
    try {
      const res = await api('/api/mcps/' + encodeURIComponent(id) + '/probe', { method: 'POST' });
      state.mcps = await api('/api/mcps');
      renderSettings();
      toast(`Discovered ${res.count} tool(s) from ${id}`);
    } catch (e) { toast('Probe failed: ' + e.message); }
  }

  function renderSplit() {
    const pane = document.getElementById('split-pane');
    if (!pane) return;
    const compose = pane.querySelector('.split-compose');
    if (state.race.open) {
      pane.classList.add('race-open');
      pane.style.display = 'flex';
      if (compose) compose.style.display = 'none';
      const head = document.getElementById('split-head');
      const tl = document.getElementById('split-tl');
      const hasResults = state.race.results.length > 0;
      head.innerHTML = `
        <span><b>⚔ RACE / COUNCIL</b> <span class="muted">(${state.race.drivers.length} drivers)</span></span>
        <span class="row" style="gap:6px; flex-shrink:0;">
          ${hasResults ? `
            <select class="pill" style="font-size:10px;" onchange="state.race.judgeDriver=this.value" title="Judge driver to merge answers">
              ${RACE_DRIVERS.map(d => `<option value="${d}" ${state.race.judgeDriver === d ? 'selected' : ''}>JUDGE: ${esc(driverLabel(d))}</option>`).join('')}
            </select>
            <button class="pill pill-primary" ${state.race.merging ? 'disabled' : ''} onclick="resolveRace('merge')">${state.race.merging ? 'MERGING…' : '⚖ MERGE WITH JUDGE'}</button>
          ` : ''}
          <button class="act" onclick="toggleRaceMode(false)" title="Close Race / Council">×</button>
        </span>`;
      const chips = RACE_DRIVERS.map(d => {
        const on = state.race.drivers.includes(d);
        return `<button class="race-chip ${on ? 'on' : ''}" onclick="toggleRaceDriver('${d}')">${on ? '●' : '○'} ${esc(driverLabel(d))}</button>`;
      }).join('');
      let bodyHtml = `
        <div class="race-bar">
          <span class="muted" style="font-size:10px;">PICK 2–4:</span>
          ${chips}
        </div>
        <div class="race-bar" style="gap:6px;">
          <input id="race-prompt-in" style="flex:1; min-width:160px; padding:5px 8px; font-size:11px;" placeholder="Prompt to race across selected drivers (or uses main composer)…" value="${esc(state.race.prompt)}" onkeydown="if(event.key==='Enter'){event.preventDefault();startRace();}" />
          <button class="pill pill-primary" ${state.race.running ? 'disabled' : ''} onclick="startRace()">${state.race.running ? 'RACING…' : '⚔ RUN RACE'}</button>
        </div>`;
      if (state.race.running) {
        bodyHtml += `<div class="race-grid">${state.race.drivers.map(d => `
          <div class="race-col">
            <div class="race-col-head"><strong>${esc(driverLabel(d))}</strong><span class="muted"><span class="live-braille" style="color:var(--primary);">⠋</span> running…</span></div>
            <div class="race-col-body muted">Waiting for response…</div>
          </div>`).join('')}</div>`;
      } else if (hasResults) {
        bodyHtml += `<div class="race-grid">${state.race.results.map((r, i) => `
          <div class="race-col">
            <div class="race-col-head">
              <strong>${esc(driverLabel(r.driver))}</strong>
              <span class="muted">${esc(r.model)} · ${(r.duration_ms / 1000).toFixed(1)}s</span>
            </div>
            <div class="race-col-body md">${r.error ? `<span style="color:var(--error);">${esc(r.error)}</span>` : renderMd(r.reply_text)}</div>
            <div class="race-col-foot">
              <span class="muted">${(r.input_tokens + r.output_tokens).toLocaleString()} tok${r.estimated_usd > 0 ? ' · $' + r.estimated_usd.toFixed(4) : ''}</span>
              ${r.error ? '' : `<button class="pill pill-primary" onclick="resolveRace('pick', ${i})">★ PICK WINNER</button>`}
            </div>
          </div>`).join('')}</div>`;
      } else {
        bodyHtml += `<div class="muted" style="padding:20px; text-align:center; font-size:11px;">Choose 2–4 drivers above and press <b>RUN RACE</b>. Compare answers side by side, then pick a winner to continue the chat or ask a judge to merge them.</div>`;
      }
      tl.innerHTML = bodyHtml;
      return;
    }

    pane.classList.remove('race-open');
    if (compose) compose.style.display = '';
    const s = state.sessions.find(x => x.id === state.splitId);
    if (!s || state.splitId === state.activeId) { state.splitId = null; pane.style.display = 'none'; return; }
    pane.style.display = 'flex';
    const busy = s.status === 'thinking' || s.status === 'running';
    document.getElementById('split-head').innerHTML = `
      <span style="overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">${busy ? '<span class="live-braille" style="color:var(--primary);">⠋</span>' : '◫'} <b>${esc(s.name)}</b> <span class="muted">${esc(DRIVER_LABEL[s.driver] || s.driver)} · ${esc(String(s.status).replace(/_/g, ' '))}</span></span>
      <span class="row" style="gap:4px; flex-shrink:0;">
        ${busy ? `<button class="act" onclick="stopSession('${s.id}')" title="Stop this chat">■ STOP</button>` : ''}
        <button class="act" onclick="swapSplit()" title="Make this the main chat">⇄ SWAP</button>
        <button class="act" onclick="closeSplit()" title="Close split view">×</button>
      </span>`;
    renderSplitBody();
  }

  function renderSplitBody() {
    const el = document.getElementById('split-tl');
    const s = state.sessions.find(x => x.id === state.splitId);
    if (!el || !s) return;
    if (s.timeline_lazy) { el.innerHTML = '<div class="muted" style="margin:auto;">Loading…</div>'; return; }
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 120;
    const parts = s.timeline.map(item => {
      if (item.type === 'user_prompt') return `<div class="split-user">${esc(item.text)}</div>`;
      if (item.type === 'assistant_message') return `<div class="split-bot md">${renderMd(item.text)}</div>`;
      if (item.type === 'tool_call') return `<div class="split-tool">${item.ok === false ? '✕' : '▸'} ${esc(item.tool_name || 'tool')} ${esc(String(item.detail || '').slice(0, 80))}</div>`;
      if (item.type === 'gate') return `<div class="split-tool" style="color:var(--warning);">⚠ gate: ${esc(item.summary || '')} — answer it in this chat's main view (⇄ SWAP)</div>`;
      return '';
    });
    const stream = state.streamBuffers[s.id];
    if (stream) parts.push(`<div class="split-bot md">${renderMd(stream)}</div>`);
    else if (s.status === 'thinking' || s.status === 'running') parts.push(`<div class="split-tool"><span class="live-braille" style="color:var(--primary);">⠋</span> ${esc(s.thinking_text || 'working…')}</div>`);
    el.innerHTML = parts.join('') || '<div class="muted" style="margin:auto;">Empty chat — send something below.</div>';
    if (nearBottom || !el.dataset.sid || el.dataset.sid !== s.id) el.scrollTop = el.scrollHeight;
    el.dataset.sid = s.id;
  }

  async function sendSplit() {
    const inp = document.getElementById('split-input');
    const s = state.sessions.find(x => x.id === state.splitId);
    let text = inp.value.trim();
    if (!text || !s) return;
    if (s.status === 'thinking' || s.status === 'running') { toast('That chat is still working'); return; }
    if (text.startsWith('/')) {
      await loadSlashPrompts();
      const cmd = expandSlash(text);
      if (cmd?.text) text = cmd.text;
      else if (cmd?.run) { toast('Built-in commands work in the main chat'); return; }
    }
    inp.value = '';
    try {
      const res = await api(`/api/sessions/${s.id}/prompt`, { method: 'POST', body: JSON.stringify({ text, attachments: [] }) });
      const updated = res.status && res.session ? res.session : res;
      const idx = state.sessions.findIndex(x => x.id === updated.id);
      if (idx >= 0) state.sessions[idx] = updated;
      renderSplit();
    } catch (e) { toast('Error: ' + e.message); inp.value = text; }
  }

  /* ---------- Message actions ---------- */
  async function copyText(text, btn) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const ta = document.createElement('textarea');
      ta.value = text; document.body.appendChild(ta); ta.select();
      document.execCommand('copy'); ta.remove();
    }
    if (btn) {
      const old = btn.textContent;
      btn.textContent = 'COPIED ✓'; btn.classList.add('ok');
      setTimeout(() => { btn.textContent = old; btn.classList.remove('ok'); }, 1200);
    }
  }
  function copyEntry(key, btn) { copyText(COPY_STORE.get(key) || '', btn); }
  function copyCode(idx, btn) { copyText(COPY_STORE.get('code:' + idx) || '', btn); }

  async function forkAt(entryId) {
    const s = activeSession();
    if (!s) return;
    try {
      const fork = await api(`/api/sessions/${s.id}/fork`, { method: 'POST', body: JSON.stringify({ upto_entry_id: entryId }) });
      if (!state.sessions.some(x => x.id === fork.id)) state.sessions.unshift(fork);
      selectSession(fork.id);
      toast('Forked → ' + fork.name + ' (pick any driver and keep going)');
      document.getElementById('prompt-input').focus();
    } catch (e) { toast('Fork error: ' + e.message); }
  }

  async function retryTurn(turn, text) {
    const s = activeSession();
    if (!s) return;
    state.editingEntry = null;
    // Optimistically drop the old turn so the UI reacts instantly.
    const pos = s.timeline.findIndex(e => e.type === 'user_prompt' && e.turn === turn);
    if (pos >= 0) { s.timeline = s.timeline.slice(0, pos); s.status = 'thinking'; renderAll(); }
    try {
      const updated = await api(`/api/sessions/${s.id}/retry`, { method: 'POST', body: JSON.stringify({ turn, text: text ?? null }) });
      const idx = state.sessions.findIndex(x => x.id === updated.id);
      if (idx >= 0) state.sessions[idx] = updated;
      refreshQuotas();
      renderAll();
    } catch (e) {
      toast('Retry error: ' + e.message);
      try { const fresh = await api(`/api/sessions/${s.id}`); const i = state.sessions.findIndex(x => x.id === fresh.id); if (i >= 0) state.sessions[i] = fresh; renderAll(); } catch {}
    }
  }
  function startEdit(key) {
    state.editingEntry = key;
    renderTimeline();
    const ta = document.getElementById('edit-' + key);
    if (ta) { ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); }
  }
  function submitEdit(turn, key) {
    const ta = document.getElementById('edit-' + key);
    const text = ta?.value.trim();
    if (!text) return;
    retryTurn(turn, text);
  }

  async function reimportActive() {
    const s = activeSession();
    if (!s?.source) return;
    try {
      const r = await api('/api/import', { method: 'POST', body: JSON.stringify({ items: [{ app: s.source.app, external_id: s.source.external_id }] }) });
      const full = await api(`/api/sessions/${s.id}`);
      const idx = state.sessions.findIndex(x => x.id === s.id);
      if (idx >= 0) state.sessions[idx] = full;
      renderAll();
      toast(r.updated ? 'Pulled in new turns' : 'Already up to date');
    } catch (e) { toast('Re-sync failed: ' + e.message); }
  }

  async function togglePin(id, ev) {
    ev?.stopPropagation();
    try {
      const updated = await api(`/api/sessions/${id}/pin`, { method: 'POST' });
      const idx = state.sessions.findIndex(s => s.id === updated.id);
      if (idx >= 0) state.sessions[idx] = updated;
      renderFleet();
    } catch (e) { toast('Pin error: ' + e.message); }
  }

  /** Files a reply mentions, plus the ones its tool calls touched since the user's message. */
  function turnFilePaths(timeline, idx) {
    let text = timeline[idx].text || '';
    for (let i = idx - 1; i >= 0 && timeline[i].type !== 'user_prompt'; i--) {
      if (timeline[i].type === 'tool_call' && timeline[i].ok !== false && timeline[i].tool_name !== 'driver_error') text += ' \n' + (timeline[i].detail || '');
    }
    return filePathsIn(text);
  }

  function renderInspector() {
    ['files', 'diff', 'term', 'tasks', 'web', 'mcp', 'memory', 'preview'].forEach(t => {
      document.getElementById('itab-' + t)?.classList.toggle('on', t === state.inspector);
    });
    positionSeg('inspector-tabs');
    const body = document.getElementById('inspector-body');
    const s = activeSession();
    placePreviewPane();
    if (state.inspector === 'preview') {
      if (PV.open && !PV.max) return;
      body.innerHTML = `<div class="muted" style="font-size:11px; line-height:1.6; padding:4px;">
        ${PV.open ? 'The preview is open large beside the chat.' : 'Nothing open. Click a file chip under a reply, an HTML, image, PDF or Office file in FILES, or "Open large" on a diagram.'}
        ${PV.tabs.length && !PV.open ? `<div style="margin-top:8px; display:flex; flex-direction:column; gap:4px;">${PV.tabs.map((t, i) => `<button class="box" style="padding:5px 8px; text-align:left;" onclick="PV.active=${i}; PV.open=true; showPreview();">${esc(t.name)}</button>`).join('')}</div>` : ''}
      </div>`;
      return;
    }

    if (state.inspector === 'files') {
      if (state.previewPath) {
        body.innerHTML = `
          <div style="display:flex; flex-direction:column; gap:8px;">
            <div style="display:flex; justify-content:space-between; align-items:center; gap:6px;">
              <button class="pill" onclick="state.previewPath=null; state.previewContent=null; renderInspector();">← FILES</button>
              <div class="row" style="gap:4px;">
                <button class="pill" onclick="attachPath(${jsArg(state.previewPath)})">+ ATTACH</button>
                <button class="pill" onclick="revealInExplorer(${jsArg(state.previewPath)})" title="Open in Explorer">↗</button>
              </div>
            </div>
            <div class="muted" style="font-size:10px; word-break:break-all;">${esc(cleanPath(state.previewPath))}</div>
            <pre class="box mono" style="padding:10px; font-size:11px; overflow-x:auto; white-space:pre-wrap; user-select:text; line-height:1.5;">${esc(state.previewContent)}</pre>
          </div>`;
      } else {
        body.innerHTML = `
          <div style="display:flex; flex-direction:column; gap:6px;">
            <div style="display:flex; justify-content:space-between; align-items:center; gap:6px; margin-bottom:4px;">
              <div class="row" style="gap:4px; min-width:0;">
                ${state.fsParent ? `<button class="pill" onclick="loadFiles(${jsArg(state.fsParent)})" title="Parent folder">..</button>` : ''}
                <span class="muted" style="font-size:11px; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; direction:rtl; text-align:left;" title="${esc(cleanPath(state.fsDir))}">${esc(cleanPath(state.fsDir))}</span>
              </div>
              <button class="pill pill-primary" onclick="pickProjectFolder()">OPEN</button>
            </div>
            ${state.fsEntries.map(e => `
              <div class="box" style="width:100%; padding:6px 8px; display:flex; justify-content:space-between; align-items:center; gap:6px; font-size:11px;">
                <button style="flex:1; text-align:left; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;" onclick="${e.is_dir ? `loadFiles(${jsArg(e.path)})` : `previewFile(${jsArg(e.path)})`}">
                  ${e.is_dir ? '▸ ' : '  '}${esc(e.name)}
                </button>
                <div class="row" style="gap:4px; flex-shrink:0;">
                  ${!e.is_dir ? `<button class="pill" style="padding:1px 5px;" title="Attach to prompt" onclick="attachPath(${jsArg(e.path)})">+</button>` : ''}
                  <button class="pill" style="padding:1px 5px;" title="Reveal in Explorer" onclick="revealInExplorer(${jsArg(e.path)})">↗</button>
                </div>
              </div>
            `).join('') || '<div class="muted">Empty folder</div>'}
          </div>`;
      }
    } else if (state.inspector === 'diff') {
      const gd = state.gitDiff;
      const lines = (gd.diff || '').split('\n').map(l => {
        if (l.startsWith('+') && !l.startsWith('+++')) return `<span class="diff-add">${esc(l)}</span>`;
        if (l.startsWith('-') && !l.startsWith('---')) return `<span class="diff-del">${esc(l)}</span>`;
        return `<span style="display:block; padding:0 4px;">${esc(l)}</span>`;
      }).join('');
      body.innerHTML = `
        <div style="display:flex; flex-direction:column; gap:8px;">
          <div style="display:flex; justify-content:space-between; align-items:center; gap:6px; flex-wrap:wrap;">
            <strong>CHANGED (${(gd.changed_files || []).length})</strong>
            <div class="row" style="gap:4px;">
              <button class="pill" onclick="commitChanges()" title="Stage & commit all changes">COMMIT</button>
              <button class="pill pill-primary" onclick="mergeActiveSession()" title="Fast-forward merge session">MERGE</button>
              <button class="pill" onclick="loadGitDiff(state.fsDir).then(renderInspector)">↻</button>
            </div>
          </div>
          ${!gd.is_git ? '<div class="box muted" style="padding:10px;">Active folder is not a git repository.</div>' : `
            ${(gd.changed_files || []).map(f => `
              <div class="box" style="padding:6px 8px; display:flex; justify-content:space-between; align-items:center; gap:6px; font-size:11px;">
                <button style="flex:1; text-align:left; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;" onclick="previewFile(${jsArg(f.full_path)})">
                  <span style="color:var(--primary); font-weight:700;">${esc(f.status)}</span> ${esc(f.rel_path)}
                </button>
                <button class="pill" style="padding:1px 5px;" title="Jump to file in Explorer" onclick="revealInExplorer(${jsArg(f.full_path)})">↗</button>
              </div>
            `).join('') || '<div class="muted" style="font-size:11px;">Working tree clean.</div>'}
            ${(gd.hunks && gd.hunks.length) ? gd.hunks.map((h, idx) => {
              const hlines = (h.preview || '').split('\n').map(l => {
                if (l.startsWith('+')) return `<span class="diff-add">${esc(l)}</span>`;
                if (l.startsWith('-')) return `<span class="diff-del">${esc(l)}</span>`;
                return `<span style="display:block; padding:0 4px;">${esc(l)}</span>`;
              }).join('');
              return `<div class="box" style="overflow:hidden;">
                <div style="display:flex; justify-content:space-between; align-items:center; gap:6px; padding:5px 8px; border-bottom:1px var(--border-style) var(--border); font-size:10px; background:color-mix(in srgb, var(--bg) 50%, var(--card));">
                  <span style="overflow:hidden; text-overflow:ellipsis; white-space:nowrap;" title="${esc(h.file + ' ' + h.header)}"><b>${esc(h.file)}</b> <span class="muted">${esc(h.header)}</span></span>
                  <span class="row" style="gap:4px; flex-shrink:0;">
                    <button class="act" style="color:var(--success);" onclick="applyDiffHunk(${idx}, true)" title="Stage this hunk">✓ STAGE</button>
                    <button class="act" style="color:var(--error);" onclick="applyDiffHunk(${idx}, false)" title="Revert this hunk">✕ REVERT</button>
                  </span>
                </div>
                <pre class="mono" style="padding:6px; font-size:11px; white-space:pre-wrap; word-break:break-all; line-height:1.4; user-select:text; margin:0;">${hlines}</pre>
              </div>`;
            }).join('') : (gd.diff ? `<pre class="box mono" style="padding:8px; font-size:11px; white-space:pre-wrap; word-break:break-all; line-height:1.45; user-select:text;">${lines}</pre>` : '')}
          `}
        </div>`;
    } else if (state.inspector === 'term') {
      renderTerminalTab(body);
    } else if (state.inspector === 'tasks') {
      const worktreeBanner = s?.worktree_path
        ? `<div class="box" style="padding:8px; margin-bottom:10px; font-size:10.5px;"><strong>ISOLATED WORKTREE</strong><div class="muted" style="word-break:break-all; margin-top:3px;">${esc(cleanPath(s.worktree_path))} (${esc(s.branch)})</div></div>`
        : '';
      const plannerCard = `
        <div class="box surface" style="padding:10px; margin-bottom:10px; display:flex; flex-direction:column; gap:6px;">
          <strong style="font-size:11px;">⚡ PLANNER → WORKERS (WORKTREES)</strong>
          <div class="muted" style="font-size:10px;">Planner writes subtasks; each worker runs in its own git worktree and merges back for diff review.</div>
          <textarea id="plan-goal-in" rows="2" style="width:100%; font-size:11px; padding:6px;" placeholder="Describe the multi-part goal…"></textarea>
          <div class="row" style="gap:6px; flex-wrap:wrap;">
            <select id="plan-worker-drv" class="pill" style="font-size:10px; flex:1;">
              ${RACE_DRIVERS.map(d => `<option value="${d}" ${d === 'groq_api' ? 'selected' : ''}>WORKER: ${esc(driverLabel(d))}</option>`).join('')}
            </select>
            <button class="pill pill-primary" id="plan-run-btn" onclick="runPlannerWorkers()">RUN PLAN</button>
          </div>
        </div>`;
      const stepsHtml = s && s.tasks.length ? s.tasks.map(t => `
        <div class="box" style="padding:8px; margin-bottom:8px;">
          <div>${t.status === 'done' ? '[x]' : t.status === 'in_progress' ? '[>]' : '[ ]'} ${esc(t.title)}</div>
          <div class="muted" style="font-size:11px; margin-top:4px;">${t.status.toUpperCase()}</div>
        </div>
      `).join('') : '<div class="muted" style="font-size:11px;">Run a prompt or launch Planner → Workers above.</div>';
      body.innerHTML = worktreeBanner + plannerCard + stepsHtml;
    } else if (state.inspector === 'web') {
      renderWebTab(body);
    } else if (state.inspector === 'mcp') {
      body.innerHTML = state.mcps.map(m => `
        <div class="box" style="padding:10px; margin-bottom:8px; display:flex; justify-content:space-between; align-items:center; gap:8px;">
          <div>
            <strong>${m.enabled ? '●' : '○'} ${esc(m.name)}</strong>
            <div class="muted" style="font-size:11px;">${m.tool_count} tools · ${m.transport}</div>
          </div>
          <button class="pill" onclick="toggleMcp('${m.id}')">${m.enabled ? 'ON' : 'OFF'}</button>
        </div>
      `).join('');
    } else {
      body.innerHTML = `
        <div style="display:flex; flex-direction:column; gap:8px;">
          <div class="muted" style="font-size:11px;">CROSS-DRIVER PROJECT MEMORY (SQLite)</div>
          <input id="mem-key" placeholder="key (e.g. test_cmd)" style="padding:6px 8px; font-size:11px;" />
          <input id="mem-val" placeholder="value (e.g. cargo test --workspace)" style="padding:6px 8px; font-size:11px;" />
          <button class="pill pill-primary" onclick="addMemoryEntry()">+ SAVE MEMORY</button>
          <div style="margin-top:6px;">
            ${state.memory.map(m => `
              <div class="box" style="padding:8px; margin-bottom:6px; font-size:11px;">
                <div><strong>${esc(m.key)}</strong> <span class="muted">(${esc(m.source_driver)})</span></div>
                <div class="muted" style="margin-top:3px;">${esc(m.value)}</div>
              </div>
            `).join('') || '<div class="muted" style="font-size:11px;">No saved project memory yet.</div>'}
          </div>
        </div>`;
    }
  }

  function renderSettings() {
    ['assistants', 'api', 'themes', 'usage', 'voice', 'mcp', 'ext', 'general', 'remote'].forEach(t => {
      const btn = document.getElementById('stab-' + t);
      if (btn) btn.style.borderColor = t === state.settingsTab ? 'var(--primary)' : 'var(--border)';
    });
    const body = document.getElementById('settings-body');
    if (state.settingsTab === 'assistants') { body.innerHTML = renderAssistantSettings(); return; }

    if (state.settingsTab === 'api') {
      const p = state.providers || {};
      body.innerHTML = `
        <div style="display:flex; justify-content:space-between; align-items:center; margin-bottom:12px;">
          <div><h3>00 / API KEYS, BASE URLS & CLI MODEL OVERRIDES</h3><div class="muted" style="font-size:10px; margin-top:4px;">Keys are kept in the Windows Credential Manager, not in the OXIDE database, and only their last 4 characters are shown here.</div></div>
          <button class="pill pill-primary" onclick="saveProviderSettings()">SAVE API & MODELS</button>
        </div>
        <div class="grid-2">
          <div class="box surface" style="padding:12px; display:flex; flex-direction:column; gap:8px;">
            <strong>GROQ API</strong>
            <label style="font-size:11px;">API Key <input id="p-groq-key" type="password" value="${esc(p.groq_api_key || '')}" placeholder="gsk_..." style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
            <label style="font-size:11px;">Model <input id="p-groq-model" value="${esc(p.groq_model || 'llama-3.3-70b-versatile')}" style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
          </div>
          <div class="box surface" style="padding:12px; display:flex; flex-direction:column; gap:8px;">
            <strong>CODEX & CLAUDE CLI OVERRIDES</strong>
            <label style="font-size:11px;">Codex Model Override (-m) <input id="p-codex-model" value="${esc(p.codex_model || '')}" placeholder="e.g. o3 or gpt-5-codex" style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
            <label style="font-size:11px;">Claude Model Override (--model) <input id="p-claude-model" value="${esc(p.claude_model || '')}" placeholder="e.g. sonnet or opus" style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
          </div>
          <div class="box surface" style="padding:12px; display:flex; flex-direction:column; gap:8px;">
            <strong>GEMINI CLI / GOOGLE API</strong>
            <label style="font-size:11px;">GEMINI_API_KEY <input id="p-gemini-key" type="password" value="${esc(p.gemini_api_key || '')}" placeholder="AIza..." style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
            <label style="font-size:11px;">Gemini Model Override (-m) <input id="p-gemini-model" value="${esc(p.gemini_model || '')}" placeholder="e.g. gemini-2.5-pro" style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
          </div>
          <div class="box surface" style="padding:12px; display:flex; flex-direction:column; gap:8px;">
            <strong>OPENAI / CUSTOM CLOUD API</strong>
            <label style="font-size:11px;">API Key <input id="p-openai-key" type="password" value="${esc(p.openai_api_key || '')}" placeholder="sk-..." style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
            <label style="font-size:11px;">Base URL <input id="p-openai-url" value="${esc(p.openai_base_url || 'https://api.openai.com/v1')}" style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
            <label style="font-size:11px;">Model <input id="p-openai-model" value="${esc(p.openai_model || 'gpt-4.1')}" style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
          </div>
          <div class="box surface" style="padding:12px; display:flex; flex-direction:column; gap:8px;">
            <strong>LOCAL GPU SERVER (vLLM / OLLAMA)</strong>
            <label style="font-size:11px;">Base URL <input id="p-local-url" value="${esc(p.local_base_url || 'http://127.0.0.1:8000/v1')}" placeholder="http://127.0.0.1:11434/v1" style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
            <label style="font-size:11px;">Model <input id="p-local-model" value="${esc(p.local_model || 'qwen2.5-coder-32b')}" style="width:100%; padding:5px 8px; margin-top:3px;" /></label>
          </div>
          <div class="box surface" style="padding:12px; display:flex; flex-direction:column; gap:8px;">
            <strong>AUTO DRIVER FALLBACK ORDER</strong>
            <label style="font-size:11px;">Priority (comma-separated driver IDs)
              <input id="p-auto-order" value="${esc((p.auto_fallback_order || ['claude_cli','codex_cli','antigravity_cli','gemini_cli','groq_api']).join(', '))}" style="width:100%; padding:5px 8px; margin-top:3px;" />
            </label>
            <div class="muted" style="font-size:10px;">Used by AUTO (QUOTA-AWARE) to pick a driver with quota left and fail over mid-chat on rate/usage limits.</div>
          </div>
        </div>`;
    } else if (state.settingsTab === 'themes') {
      body.innerHTML = `
        <h3 style="margin-bottom:6px;">01 / THEMES, COLOR SCHEMES & REACTIVE BACKDROPS</h3>
        <div class="row" style="margin:12px 0; flex-wrap:wrap; gap:6px;">
          <span class="muted">BACKDROP ANIMATION:</span>
          ${BACKDROP_MODES.map(m => `<button class="pill ${state.backdropMode === m ? 'pill-primary' : ''}" onclick="setBackdropMode('${m}')">${m.toUpperCase()}</button>`).join('')}
        </div>
        <div class="row" style="margin:0 0 12px; gap:8px;">
          <button class="pill ${state.simpleMotion ? 'pill-primary' : ''}" onclick="state.simpleMotion=!state.simpleMotion; persistPrefs(); requestBackdropFrame(); renderSettings();">${state.simpleMotion ? 'ON' : 'OFF'}</button>
          <span class="muted" style="font-size:11px;">Motion in Simple mode: animate the backdrop in Simple too (Pro always animates; off when Windows asks for reduced motion)</span>
        </div>
        <div class="grid-2">
          ${Object.entries(THEMES).map(([id, th]) => `
            <div class="box surface" style="padding:12px; border-color:${state.theme === id ? 'var(--primary)' : 'var(--border)'};" onclick="setTheme('${id}')">
              <div style="display:flex; justify-content:space-between;"><strong>${th.name}</strong><span class="muted">${state.theme === id ? '● ACTIVE' : ''}</span></div>
              <div class="muted" style="font-size:11px; margin:6px 0 10px;">${th.desc}</div>
              <div class="row" style="flex-wrap:wrap; gap:6px;">
                ${th.schemes.map((sc, i) => `
                  <button class="pill" style="display:flex; align-items:center; gap:5px; border-color:${state.theme === id && state.schemes[id] === i ? 'var(--primary)' : 'var(--border)'};" onclick="event.stopPropagation(); setTheme('${id}', ${i});">
                    <span class="swatch" style="background:${sc.dot};"></span><span>${sc.name}</span>
                  </button>
                `).join('')}
              </div>
            </div>
          `).join('')}
        </div>`;
    } else if (state.settingsTab === 'usage') {
      const subs = state.quotas.filter(q => ['claude_cli', 'codex_cli', 'gemini_cli'].includes(q.driver));
      const apis = state.quotas.filter(q => ['groq_api', 'open_ai_compatible'].includes(q.driver));
      const win = (q, label) => (q.windows || []).find(w => w.label === label);
      const manualVal = w => w && w.source === 'manual' && w.percent_remaining != null ? Math.round(w.percent_remaining) : '';
      const toLocal = iso => { if (!iso) return ''; const d = new Date(iso); d.setMinutes(d.getMinutes() - d.getTimezoneOffset()); return d.toISOString().slice(0, 16); };
      body.innerHTML = `
        <div style="display:flex; justify-content:space-between; align-items:center; margin-bottom:6px;">
          <h3>02 / SUBSCRIPTION USAGE & LIMITS</h3>
          <button class="pill pill-primary" onclick="saveLinkedLimits()">SAVE CALIBRATION</button>
        </div>
        <div class="muted" style="font-size:11px; line-height:1.6; margin-bottom:10px;">
          <span class="src live">LIVE</span> read from the CLI's own rate-limit records ·
          <span class="src estimated">EST</span> measured from local logs ·
          <span class="src">MANUAL</span> your calibration. OXIDE never calls the providers or reads your credentials.
          Copy the % from the provider's usage page (e.g. Claude <code>/usage</code>, Codex <code>/status</code>) when you want the bars exact.
        </div>
        <div class="grid-2">
          ${subs.map(q => {
            const idx = state.quotas.indexOf(q);
            const isGem = q.driver === 'gemini_cli';
            const fh = win(q, isGem ? 'daily' : '5h'), wk = win(q, 'weekly');
            return `
            <div class="box surface" style="padding:12px; display:flex; flex-direction:column; gap:8px;">
              <div style="display:flex; justify-content:space-between; align-items:center;">
                <strong>${esc(q.provider)}${q.plan ? ` <span class="badge">${esc(q.plan.toUpperCase())}</span>` : ''}</strong>
                <span style="color:${q.connected ? 'var(--success)' : 'var(--muted)'}; font-size:11px;">${q.connected ? '● CLI FOUND' : '○ CLI NOT FOUND'}</span>
              </div>
              ${usageRows(q)}
              <label style="display:flex; justify-content:space-between; align-items:center; font-size:11px;">
                <span>${isGem ? 'DAILY' : '5-HOUR'} % LEFT ${q.driver === 'codex_cli' ? '<span class="muted">(live wins)</span>' : ''}</span>
                <input id="q-5h-${idx}" type="number" min="0" max="100" value="${manualVal(fh)}" placeholder="—" style="width:68px; padding:3px 6px; text-align:right;" />
              </label>
              ${isGem ? '' : `
              <label style="display:flex; justify-content:space-between; align-items:center; font-size:11px;">
                <span>WEEKLY % LEFT</span>
                <input id="q-wk-${idx}" type="number" min="0" max="100" value="${manualVal(wk)}" placeholder="—" style="width:68px; padding:3px 6px; text-align:right;" />
              </label>
              <label style="display:flex; justify-content:space-between; align-items:center; font-size:11px; gap:8px;">
                <span>WEEKLY RESETS AT</span>
                <input id="q-wr-${idx}" type="datetime-local" value="${toLocal(wk?.resets_at)}" style="padding:3px 6px;" />
              </label>`}
              ${q.note ? `<div class="muted" style="font-size:10px; line-height:1.5;">${esc(q.note)}</div>` : ''}
              ${q.binary_path ? `<div class="muted" style="font-size:10px; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;" title="${esc(q.binary_path)}">BIN: ${esc(q.binary_path)}</div>` : ''}
            </div>`;
          }).join('')}
          ${apis.map(q => {
            const idx = state.quotas.indexOf(q);
            return `
            <div class="box surface" style="padding:12px; display:flex; flex-direction:column; gap:8px;">
              <div style="display:flex; justify-content:space-between;"><strong>${esc(q.provider)}</strong><span style="color:${q.connected ? 'var(--success)' : 'var(--muted)'}; font-size:11px;">${q.connected ? '● KEY SET' : '○ NO KEY'}</span></div>
              <div style="font-size:16px; font-weight:700; color:var(--primary);">$${q.usd_spent_today.toFixed(3)} <span class="muted" style="font-size:11px; font-weight:400;">today</span></div>
              <label style="display:flex; justify-content:space-between; align-items:center; font-size:11px;">
                <span>MONTHLY CAP ($)</span>
                <input id="q-bud-${idx}" type="number" step="1" min="0" value="${q.usd_monthly_budget ?? ''}" placeholder="25" style="width:74px; padding:3px 6px; text-align:right;" />
              </label>
            </div>`;
          }).join('')}
        </div>`;
    } else if (state.settingsTab === 'voice' && state.voice) {
      const v = state.voice;
      body.innerHTML = `
        <h3 style="margin-bottom:12px;">03 / VOICE — LOCAL & CLOUD STT + TTS</h3>
        <div class="box surface" style="padding:14px; display:flex; flex-direction:column; gap:10px;">
          <label>STT Backend
            <select id="stt-backend" style="width:100%; padding:6px; margin-top:4px;">
              ${['local_whisper','gemini_cloud','groq_cloud','open_ai_cloud','custom_open_ai_compatible'].map(k => `<option value="${k}" ${v.stt_backend === k ? 'selected' : ''}>${k.toUpperCase()}</option>`).join('')}
            </select>
          </label>
          <label>STT Model <input id="stt-model" value="${esc(v.stt_model)}" style="width:100%; padding:6px; margin-top:4px;" /></label>
          <label>Custom STT Endpoint (optional) <input id="stt-endpoint" value="${esc(v.stt_endpoint || '')}" placeholder="http://127.0.0.1:8080/v1/audio/transcriptions" style="width:100%; padding:6px; margin-top:4px;" /></label>
          <hr style="border:none; border-top:1px var(--border-style) var(--border);" />
          <label>TTS Backend
            <select id="tts-backend" style="width:100%; padding:6px; margin-top:4px;">
              ${['os_native','local_piper','local_kokoro','gemini_cloud','open_ai_cloud','eleven_labs_cloud','custom_open_ai_compatible'].map(k => `<option value="${k}" ${v.tts_backend === k ? 'selected' : ''}>${k.toUpperCase()}</option>`).join('')}
            </select>
          </label>
          <div class="muted" style="font-size:10.5px;">Local voice stays optional with 0 MB RAM overhead when idle: place <code>whisper-cli</code> + <code>ggml-*.bin</code> and/or <code>piper</code> + <code>*.onnx</code> on PATH or in <code>~/.oxide/voice/</code>.</div>
          <label>TTS Voice <input id="tts-voice" value="${esc(v.tts_voice)}" style="width:100%; padding:6px; margin-top:4px;" /></label>
          <label>Custom TTS Endpoint (optional) <input id="tts-endpoint" value="${esc(v.tts_endpoint || '')}" placeholder="http://127.0.0.1:8880/v1/audio/speech" style="width:100%; padding:6px; margin-top:4px;" /></label>
          <label style="display:flex; align-items:center; gap:8px; cursor:pointer;"><input type="checkbox" id="tts-speak" ${v.speak_status_updates ? 'checked' : ''} /> Speak status updates when an agent finishes</label>
          <button class="pill pill-primary" style="align-self:flex-start; padding:7px 14px;" onclick="saveVoiceForm()">SAVE VOICE CONFIG</button>
        </div>`;
    } else if (state.settingsTab === 'mcp') {
      pcLive(false);
      body.innerHTML = `
        <h3 style="margin-bottom:12px;">04 / MCP SERVERS & PC CONTROL GATE</h3>
        <div class="box surface" style="padding:12px; margin-bottom:14px; border-color:${state.pcArmed ? 'var(--warning)' : 'var(--border)'};">
          <div style="display:flex; justify-content:space-between; align-items:center; gap:10px;">
            <div>
              <strong>${state.pcArmed ? '● PC CONTROL IS ON' : '○ PC CONTROL IS OFF'}</strong>
              <div class="muted" style="font-size:11px; margin-top:4px;">Lets agents on API drivers see your main screen and use the mouse and keyboard.</div>
            </div>
            <button class="pill ${state.pcArmed ? 'pill-danger' : 'pill-primary'}" onclick="togglePcArm()">${state.pcArmed ? 'TURN OFF' : 'TURN ON'}</button>
          </div>
          <ul class="pc-layers muted">
            <li>Off by default, and off again every time OXIDE restarts.</li>
            <li>Every click, keystroke and scroll asks for approval at <b>GATE: ASK</b> and <b>AUTO-EDIT</b>. Only <b>FULL AUTO</b> skips that.</li>
            <li>Stop it instantly: <b>■ HALT PC</b> at the top, or move your mouse into the <b>top-left corner</b> of the screen.</li>
          </ul>
          <div style="margin-top:10px; padding-top:10px; border-top:1px var(--border-style) var(--border); display:flex; justify-content:space-between; align-items:center; gap:8px; flex-wrap:wrap;">
            <div>
              <strong>WINDOW-SCOPED LOCK</strong>
              <div class="muted" style="font-size:10px;">Restrict agent mouse & keyboard actions to one chosen app.</div>
            </div>
            <span class="row" style="gap:4px;">
              <select class="pill" style="font-size:10px; max-width:220px;" onchange="setPcWindowLock(this.value)">
                <option value="">Any window (unlocked)</option>
                ${state.pcLockedApp && !state.pcWindows.some(w => (w.app || w.title) === state.pcLockedApp) ? `<option value="${esc(state.pcLockedApp)}" selected>🔒 ${esc(state.pcLockedApp)}</option>` : ''}
                ${[...new Set(state.pcWindows.map(w => w.app || w.title).filter(Boolean))].map(app => `<option value="${esc(app)}" ${state.pcLockedApp === app ? 'selected' : ''}>🔒 ${esc(app)}</option>`).join('')}
              </select>
              <button class="act" onclick="refreshPcWindows()" title="Refresh open windows">↻ APPS</button>
            </span>
          </div>
        </div>
        <div class="box" style="padding:12px; margin-bottom:14px;">
          <div style="display:flex; justify-content:space-between; align-items:center; margin-bottom:8px;">
            <strong>YOUR SCREEN</strong>
            <span class="row" style="gap:4px;">
              <button class="act" onclick="pcRefresh()">↻ SNAPSHOT</button>
              <button class="act" id="pc-live-btn" onclick="pcLive(!PCV.timer)">● LIVE</button>
            </span>
          </div>
          <div class="pc-view ${state.pcArmed ? 'live' : ''}" onclick="pcClickView(event)" oncontextmenu="event.preventDefault(); pcClickView(event)" title="${state.pcArmed ? 'Click to click on your PC (right-click for a right click)' : 'Preview only — turn PC control on to click through'}">
            <img id="pc-shot" alt="" />
          </div>
          <div id="pc-info" class="muted" style="font-size:10px; margin-top:6px;">Press SNAPSHOT to see what an agent would see.</div>
        </div>
        <div class="box surface" style="padding:12px; margin-bottom:10px; display:flex; flex-direction:column; gap:6px;">
          <strong style="font-size:11px;">ADD EXTERNAL MCP SERVER (STDIO OR HTTP)</strong>
          <div class="row" style="gap:6px; flex-wrap:wrap;">
            <input id="mcp-name" placeholder="Name (e.g. GitHub)" style="flex:1; min-width:120px; padding:5px 8px; font-size:11px;" />
            <select id="mcp-transport" class="pill" style="font-size:10px;">
              <option value="stdio">STDIO</option>
              <option value="http">HTTP</option>
            </select>
            <input id="mcp-endpoint" placeholder="Command or http://... URL" style="flex:2; min-width:160px; padding:5px 8px; font-size:11px;" />
            <input id="mcp-args" placeholder="Args (optional)" style="flex:1; min-width:110px; padding:5px 8px; font-size:11px;" />
            <button class="pill pill-primary" onclick="addMcpServer()">+ ADD</button>
          </div>
        </div>
        ${state.mcps.map(m => `
          <div class="box" style="padding:12px; margin-bottom:8px; display:flex; justify-content:space-between; align-items:center;">
            <div>
              <strong>${m.enabled ? '●' : '○'} ${esc(m.name)}</strong>
              <div class="muted" style="font-size:11px; margin-top:4px;">${esc(m.description)} (${m.tool_count} tools · ${m.transport})</div>
            </div>
            <span class="row" style="gap:4px;">
              <button class="act" onclick="probeMcpServer('${m.id}')" title="Test initialize + tools/list">PROBE</button>
              <button class="pill" onclick="toggleMcp('${m.id}')">${m.enabled ? 'ENABLED' : 'DISABLED'}</button>
            </span>
          </div>
        `).join('')}`;
    } else if (state.settingsTab === 'ext' && state.extensions) {
      const ex = state.extensions;
      body.innerHTML = `
        <h3 style="margin-bottom:6px;">05 / EXTERNAL THEMES, SKILLS & AGENTS</h3>
        <div class="muted" style="font-size:11px; margin-bottom:12px;">Drop-in directory: <code>${esc(ex.root_dir)}</code> (themes/*.toml, skills/*/SKILL.md, agents/*.toml)</div>
        <div class="grid-2">
          <div class="box" style="padding:12px;"><strong>EXTERNAL THEMES (${ex.themes.length})</strong><div class="muted" style="margin-top:6px;">${ex.themes.map(t => esc(t.name)).join(', ') || 'None installed yet'}</div></div>
          <div class="box" style="padding:12px;"><strong>EXTERNAL SKILLS (${ex.skills.length})</strong><div class="muted" style="margin-top:6px;">${ex.skills.map(s => esc(s.name)).join(', ') || 'None installed yet'}</div></div>
          <div class="box" style="padding:12px;"><strong>CUSTOM AGENTS (${ex.agents.length})</strong><div class="muted" style="margin-top:6px;">${ex.agents.map(a => esc(a.name)).join(', ') || 'None installed yet'}</div></div>
        </div>`;
    } else if (state.settingsTab === 'remote') {
      renderRemoteTab(body);
    } else if (state.settingsTab === 'general') {
      body.innerHTML = `
        <h3 style="margin-bottom:12px;">06 / GENERAL, DEFAULTS & INTERFACE</h3>
        <div class="box surface" style="padding:14px; display:flex; flex-direction:column; gap:12px;">
          <div style="display:flex; justify-content:space-between; align-items:center;">
            <div><strong>UI Size</strong><div class="muted" style="font-size:11px;">Bigger and chunkier: zooms the whole window, with thicker lines and bolder type</div></div>
            <div class="row" style="gap:4px;">
              ${[['normal', 'NORMAL'], ['big', 'BIG'], ['huge', 'HUGE']].map(([k, v]) => `<button class="pill ${state.uiSize === k ? 'pill-primary' : ''}" onclick="setUiSize('${k}')">${v}</button>`).join('')}
            </div>
          </div>
          <div style="display:flex; justify-content:space-between; align-items:center; padding-top:10px; border-top:1px var(--border-style) var(--border);">
            <div><strong>UI Font Size</strong><div class="muted" style="font-size:11px;">Adjust density across timeline & inspectors</div></div>
            <div class="row" style="gap:4px;">
              ${[12, 13, 14, 15].map(px => `<button class="pill ${state.fontSize === px ? 'pill-primary' : ''}" onclick="setFontSize(${px})">${px}px</button>`).join('')}
            </div>
          </div>
          <div style="display:flex; justify-content:space-between; align-items:center; padding-top:10px; border-top:1px var(--border-style) var(--border);">
            <div><strong>Default Execution Gate</strong><div class="muted" style="font-size:11px;">Autonomy level for new sessions</div></div>
            <select class="pill" onchange="state.defaultAutonomy=this.value; persistPrefs(); toast('Default gate -> ' + this.value.toUpperCase());">
              ${['ask','auto_edit','full_auto'].map(m => `<option value="${m}" ${state.defaultAutonomy === m ? 'selected' : ''}>${m.toUpperCase()}</option>`).join('')}
            </select>
          </div>
          <label style="display:flex; justify-content:space-between; align-items:center; padding-top:10px; border-top:1px var(--border-style) var(--border); cursor:pointer;">
            <div><strong>Chime when a chat finishes or needs approval</strong><div class="muted" style="font-size:11px;">Short sound; a different one for approvals and errors</div></div>
            <span class="row" style="gap:6px;"><button class="act" onclick="event.preventDefault(); const was=state.chime; state.chime=true; chime('done'); state.chime=was;">▶ TEST</button><input type="checkbox" ${state.chime ? 'checked' : ''} onchange="state.chime=this.checked; persistPrefs();" /></span>
          </label>
          <label style="display:flex; justify-content:space-between; align-items:center; padding-top:10px; border-top:1px var(--border-style) var(--border); cursor:pointer;">
            <div><strong>Windows notification when OXIDE is in the background</strong><div class="muted" style="font-size:11px;">Closing the window keeps OXIDE in the tray; agents keep working</div></div>
            <input type="checkbox" ${state.osNotify ? 'checked' : ''} onchange="state.osNotify=this.checked; persistPrefs();" />
          </label>
          <label style="display:flex; justify-content:space-between; align-items:center; padding-top:10px; border-top:1px var(--border-style) var(--border); cursor:pointer;">
            <div><strong>Auto-Isolate New Sessions in Git Worktrees</strong><div class="muted" style="font-size:11px;">Assign a dedicated wt/ branch per agent</div></div>
            <input type="checkbox" ${state.autoWorktree ? 'checked' : ''} onchange="state.autoWorktree=this.checked; persistPrefs();" />
          </label>
          ${state.autostart?.supported ? `
          <label style="display:flex; justify-content:space-between; align-items:center; padding-top:10px; border-top:1px var(--border-style) var(--border); cursor:pointer;">
            <div><strong>Start OXIDE with Windows</strong><div class="muted" style="font-size:11px;">Adds an optional HKCU Run entry so OXIDE launches at sign-in</div></div>
            <input type="checkbox" ${state.autostart.enabled ? 'checked' : ''} onchange="toggleAutostart(this.checked)" />
          </label>` : ''}
        </div>
        <h3 style="margin:16px 0 8px;">SCHEDULED AGENTS (CRON + WINDOWS TOAST)</h3>
        <div class="box surface" style="padding:12px; display:flex; flex-direction:column; gap:8px;">
          <div class="row" style="gap:6px; flex-wrap:wrap;">
            <input id="sch-name" placeholder="Name (e.g. Morning Tests)" style="flex:1; min-width:140px; padding:5px 8px; font-size:11px;" />
            <input id="sch-cron" placeholder="every 60m | daily 09:00 | 0 9 * * *" value="daily 09:00" style="width:200px; padding:5px 8px; font-size:11px;" />
            <select id="sch-drv" class="pill" style="font-size:10px;">
              <option value="auto">AUTO</option>
              ${RACE_DRIVERS.map(d => `<option value="${d}">${esc(driverLabel(d))}</option>`).join('')}
            </select>
            ${syncOn() ? `<select id="sch-home" class="pill" style="font-size:10px;" title="Runs on">
              <option value="server" ${machineUp('server') ? '' : 'disabled'}>RUNS ON SERVER</option>
              <option value="pc" ${machineUp('pc') ? '' : 'disabled'}>RUNS ON PC</option>
            </select>` : ''}
          </div>
          <div class="row" style="gap:6px;">
            <input id="sch-prompt" placeholder="Prompt to run (e.g. Run tests and summarize any failures)" style="flex:1; padding:5px 8px; font-size:11px;" />
            <button class="pill pill-primary" onclick="addSchedule()">+ ADD</button>
          </div>
          ${(state.schedules || []).map(scheduleRow).join('') || '<div class="muted" style="font-size:11px;">No scheduled agents yet.</div>'}
        </div>`;
    }
  }

  function renderAll() {
    renderPorts();
    renderFleet();
    renderHeader();
    renderTasks();
    renderTimeline();
    renderInspector();
    renderSplit();
  }

  function toast(msg) {
    const t = document.getElementById('toast');
    t.textContent = '> ' + msg;
    t.classList.add('show');
    clearTimeout(window._t);
    window._t = setTimeout(() => t.classList.remove('show'), 2300);
  }
  function esc(s) { return String(s ?? '').replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;'); }
