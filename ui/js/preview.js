  /* ==========================================================================
     PREVIEW PANEL — HTML, images, PDF, Markdown, CSV, Office (via LibreOffice)
     and Mermaid, shown beside the chat. Files are served by the daemon under a
     short-lived, folder-scoped preview token (never the owner token), and pages
     run in a sandboxed iframe with no access to OXIDE.
     ========================================================================== */

  const PV = { session: null, token: null, base: null, root: null, tabs: [], active: -1, open: false, max: false, caps: null };

  const PV_KINDS = {
    html: ['html', 'htm'],
    image: ['svg', 'png', 'jpg', 'jpeg', 'gif', 'webp', 'avif', 'bmp', 'ico'],
    pdf: ['pdf'],
    md: ['md', 'markdown'],
    csv: ['csv', 'tsv'],
    office: ['docx', 'doc', 'pptx', 'ppt', 'xlsx', 'xls', 'odt', 'odp', 'ods', 'rtf'],
  };
  function previewKind(path) {
    const ext = String(path).split(/[?#]/)[0].split('.').pop().toLowerCase();
    for (const [k, list] of Object.entries(PV_KINDS)) if (list.includes(ext)) return k;
    return null;
  }

  const normSlash = p => String(p).replace(/\\/g, '/');
  function baseName(p) { return normSlash(p).split('/').filter(Boolean).pop() || p; }

  /** A preview token for the active chat; minted again when the chat changes or it expired. */
  async function ensurePreviewToken(force = false) {
    const s = activeSession();
    if (!s) throw new Error('No chat open');
    if (!force && PV.token && PV.session === s.id) return PV;
    const r = await api('/api/preview/token', { method: 'POST', body: JSON.stringify({ session: s.id }) });
    if (PV.session !== s.id) { PV.tabs = []; PV.active = -1; }
    Object.assign(PV, { session: s.id, token: r.token, base: r.base, root: normSlash(r.root).replace(/^\/\/\?\//, '') });
    return PV;
  }

  /** Turns a path from a reply or from FILES into one relative to the chat folder, or null. */
  function previewRel(path) {
    let p = normSlash(path).trim().replace(/^["'`(]+|["'`),.:;]+$/g, '');
    if (/^[A-Za-z]:\//.test(p) || p.startsWith('/')) {
      const root = PV.root.replace(/\/$/, '');
      if (p.toLowerCase().startsWith(root.toLowerCase() + '/')) return p.slice(root.length + 1);
      return null;
    }
    return p.replace(/^\.\//, '');
  }
  const previewUrl = rel => PV.base + rel.split('/').map(encodeURIComponent).join('/');

  async function openPreview(path, opts = {}) {
    try { await ensurePreviewToken(); } catch (e) { toast(e.message); return false; }
    const rel = previewRel(path);
    if (rel === null) { if (!opts.quiet) toast('Preview only opens files inside this chat\'s folder'); return false; }
    const kind = previewKind(rel) || 'text';
    let i = PV.tabs.findIndex(t => t.rel === rel);
    if (i < 0) { PV.tabs.push({ rel, kind, name: baseName(rel), nonce: Date.now() }); i = PV.tabs.length - 1; }
    else PV.tabs[i].nonce = Date.now();
    PV.active = i; PV.open = true;
    showPreview();
    return true;
  }

  function openMermaidLarge(idx) {
    const code = COPY_STORE.get('code:' + idx);
    if (!code) return;
    const name = 'Diagram ' + (PV.tabs.filter(t => t.kind === 'mermaid').length + 1);
    PV.tabs.push({ rel: 'mermaid:' + idx + ':' + Date.now(), kind: 'mermaid', name, code });
    PV.active = PV.tabs.length - 1; PV.open = true;
    showPreview();
  }

  function showPreview() {
    if (state.uiMode === 'pro' && !PV.max) { state.rightCollapsed = false; applyLayout(); state.inspector = 'preview'; }
    renderPreviewPane();
    if (state.uiMode === 'pro') renderInspector(); else placePreviewPane();
  }
  function closePreview() {
    PV.open = false; PV.max = false;
    placePreviewPane();
    if (state.uiMode === 'pro' && state.inspector === 'preview') renderInspector();
  }
  function closePreviewTab(i) {
    PV.tabs.splice(i, 1);
    if (!PV.tabs.length) return closePreview();
    PV.active = Math.min(PV.active >= i ? PV.active - 1 : PV.active, PV.tabs.length - 1);
    if (PV.active < 0) PV.active = 0;
    renderPreviewPane();
  }
  function selectPreviewTab(i) { PV.active = i; renderPreviewPane(); }
  function togglePreviewMax() { PV.max = !PV.max; placePreviewPane(); renderPreviewPane(); if (state.uiMode === 'pro') renderInspector(); }

  /** The pane is one element that moves: beside the chat in Simple (or when maximised),
      inside the inspector's PREVIEW tab in Pro. Called before the inspector re-renders. */
  function placePreviewPane() {
    const pane = document.getElementById('preview-pane');
    const home = document.getElementById('workspace-pane');
    if (!pane || !home) return;
    const inInspector = state.uiMode === 'pro' && !PV.max && PV.open && state.inspector === 'preview';
    const body = document.getElementById('inspector-body');
    if (inInspector) {
      if (pane.parentElement !== body) { body.innerHTML = ''; body.appendChild(pane); }
    } else if (pane.parentElement !== home) {
      home.appendChild(pane);
    }
    pane.classList.toggle('in-inspector', inInspector);
    const beside = PV.open && !inInspector && (state.uiMode === 'simple' || PV.max);
    pane.classList.toggle('open', beside || inInspector);
    home.classList.toggle('pv-max', PV.open && PV.max);
  }

  function renderPreviewPane() {
    const pane = document.getElementById('preview-pane');
    if (!pane) return;
    const t = PV.tabs[PV.active];
    const fileTab = t && t.kind !== 'mermaid';
    pane.innerHTML = `
      <div class="pv-head">
        <div class="pv-tabs">${PV.tabs.map((x, i) => `
          <span class="pv-tab ${i === PV.active ? 'on' : ''}" title="${esc(x.rel.startsWith('mermaid:') ? x.name : x.rel)}">
            <button onclick="selectPreviewTab(${i})">${esc(x.name)}</button><button class="pv-x" onclick="closePreviewTab(${i})" title="Close">×</button>
          </span>`).join('')}</div>
        <div class="pv-acts">
          ${fileTab ? `<button class="act" onclick="previewReload()" title="Reload">↻</button>
          <button class="act" onclick="previewOpenDefault()" title="Open in its default app"><span class="cap">Open in app</span></button>
          <button class="act" onclick="previewReveal()" title="Show in folder">↗</button>` : ''}
          <button class="act" onclick="togglePreviewMax()" title="${PV.max ? 'Back beside the chat' : 'Make it big'}">${PV.max ? '⤡' : '⤢'}</button>
          <button class="act" onclick="closePreview()" title="Close preview">✕</button>
        </div>
      </div>
      <div class="pv-body" id="pv-body">${t ? previewBody(t) : '<div class="pv-empty muted">Nothing open.</div>'}</div>`;
    if (t) hydratePreview(t);
  }

  function previewBody(t) {
    const url = t.kind === 'mermaid' ? '' : previewUrl(t.rel) + '?n=' + t.nonce;
    switch (t.kind) {
      case 'html': return `<iframe class="pv-frame" sandbox="allow-scripts" referrerpolicy="no-referrer" src="${esc(url)}"></iframe>`;
      case 'pdf': return `<iframe class="pv-frame pv-pdf" src="${esc(url)}"></iframe>`;
      case 'image': return `<div class="pv-img fit" onclick="this.classList.toggle('fit')" title="Click to zoom"><img src="${esc(url)}" alt="${esc(t.name)}" onerror="this.closest('.pv-body').innerHTML='<div class=\\'pv-empty muted\\'>Could not load this file.</div>'"></div>`;
      case 'mermaid': return `<div class="pv-img fit" onclick="this.classList.toggle('fit')" title="Click to zoom" id="pv-mmd"><div class="pv-empty muted">Drawing…</div></div>`;
      case 'office': return `<div class="pv-empty muted" id="pv-office">Converting with LibreOffice…</div>`;
      default: return `<div class="pv-empty muted">Loading…</div>`;
    }
  }

  async function hydratePreview(t) {
    const body = document.getElementById('pv-body');
    if (t.kind === 'mermaid') {
      const svg = await mermaidSvg(t.code).catch(e => { body.innerHTML = `<div class="pv-empty muted">${esc(e.message)}</div>`; });
      const host = document.getElementById('pv-mmd');
      if (svg && host) host.innerHTML = `<img src="${svgDataUrl(svg)}" alt="${esc(t.name)}">`;
      return;
    }
    if (t.kind === 'office') {
      try {
        const r = await api('/api/preview/convert', { method: 'POST', body: JSON.stringify({ token: PV.token, path: t.rel }) });
        if (PV.tabs[PV.active] !== t) return;
        body.innerHTML = `<iframe class="pv-frame pv-pdf" src="${esc(r.url)}"></iframe>`;
      } catch (e) {
        if (PV.tabs[PV.active] !== t) return;
        const noLo = /LibreOffice to preview/i.test(e.message);
        body.innerHTML = `<div class="pv-empty">
          <div style="font-weight:600; margin-bottom:6px;">${noLo ? 'Install LibreOffice for previews' : 'Could not preview this file'}</div>
          <div class="muted" style="margin-bottom:10px;">${noLo ? 'OXIDE turns Word, PowerPoint and Excel files into a PDF with LibreOffice (free). Get it from libreoffice.org/download, then reopen this file.' : esc(e.message)}</div>
          <button class="pill pill-primary" onclick="previewOpenDefault()"><span class="cap">Open in default app</span></button>
        </div>`;
      }
      return;
    }
    if (['md', 'csv', 'text'].includes(t.kind)) {
      try {
        const res = await fetch(previewUrl(t.rel), { cache: 'no-store' });
        if (!res.ok) throw new Error(res.status === 404 ? 'File not found' : (await res.json().catch(() => ({}))).error || res.statusText);
        const text = await res.text();
        if (PV.tabs[PV.active] !== t) return;
        if (t.kind === 'md') body.innerHTML = `<div class="md pv-doc">${renderMd(text)}</div>`;
        else if (t.kind === 'csv') body.innerHTML = csvTable(text, t.rel.toLowerCase().endsWith('.tsv') ? '\t' : null);
        else body.innerHTML = `<pre class="mono pv-text">${esc(text.slice(0, 400000))}</pre>`;
        if (t.kind === 'md') renderMermaidIn(body);
      } catch (e) { body.innerHTML = `<div class="pv-empty muted">${esc(e.message)}</div>`; }
    }
  }

  function previewReload() { const t = PV.tabs[PV.active]; if (t) { t.nonce = Date.now(); renderPreviewPane(); } }
  async function previewOpenDefault() {
    const t = PV.tabs[PV.active]; if (!t) return;
    try { await api('/api/preview/open', { method: 'POST', body: JSON.stringify({ token: PV.token, path: t.rel }) }); toast('Opened in its default app'); }
    catch (e) { toast(e.message); }
  }
  function previewReveal() { const t = PV.tabs[PV.active]; if (t) revealInExplorer(PV.root + '/' + t.rel); }

  /* ---------- CSV ---------- */
  function parseCsv(text, delim) {
    const d = delim || ((text.split('\n')[0].match(/;/g) || []).length > (text.split('\n')[0].match(/,/g) || []).length ? ';' : ',');
    const rows = []; let row = [], cell = '', q = false;
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (q) {
        if (c === '"') { if (text[i + 1] === '"') { cell += '"'; i++; } else q = false; }
        else cell += c;
      } else if (c === '"') q = true;
      else if (c === d) { row.push(cell); cell = ''; }
      else if (c === '\n' || c === '\r') {
        if (c === '\r' && text[i + 1] === '\n') i++;
        row.push(cell); rows.push(row); row = []; cell = '';
        if (rows.length > 2000) break;
      } else cell += c;
    }
    if (cell || row.length) { row.push(cell); rows.push(row); }
    return rows;
  }
  function csvTable(text, delim) {
    const rows = parseCsv(text, delim);
    if (!rows.length) return '<div class="pv-empty muted">Empty file</div>';
    const shown = rows.slice(0, 1000);
    const [head, ...rest] = shown;
    return `<div class="pv-table-wrap"><table class="pv-table"><thead><tr>${head.map(c => `<th>${esc(c)}</th>`).join('')}</tr></thead>
      <tbody>${rest.map(r => `<tr>${r.map(c => `<td>${esc(c)}</td>`).join('')}</tr>`).join('')}</tbody></table>
      ${rows.length > shown.length ? `<div class="muted" style="padding:8px;">Showing the first ${shown.length} rows.</div>` : ''}</div>`;
  }

  /* ---------- Mermaid: one hidden sandboxed worker draws, the chat shows an <img> ---------- */
  const MMD = { frame: null, ready: null, pending: new Map(), cache: new Map(), seq: 0, failed: null };
  function mermaidTheme() {
    // Theme colours live on #app; Mermaid hangs on empty colours, so always send real ones.
    const cs = getComputedStyle(document.getElementById('app') || document.documentElement);
    const ctx = (MMD.ctx ||= document.createElement('canvas').getContext('2d'));
    // Normalise any CSS colour (color-mix, names, rgb) to the hex/rgba Mermaid understands.
    const v = (n, d) => {
      const raw = cs.getPropertyValue(n).trim();
      if (!raw || n === '--font-ui') return raw || d;
      ctx.fillStyle = d; ctx.fillStyle = raw;
      return ctx.fillStyle;
    };
    return { fg: v('--fg', '#e8e8e8'), bg: v('--bg', '#111111'), card: v('--card', '#1c1c1c'), primary: v('--primary', '#ff5a1f'),
      muted: v('--muted', '#8a8a8a'), border: v('--border', '#333333'), font: v('--font-ui', 'sans-serif') };
  }
  function mermaidWorker() {
    if (MMD.ready) return MMD.ready;
    MMD.ready = new Promise((resolve, reject) => {
      const f = document.createElement('iframe');
      f.setAttribute('sandbox', 'allow-scripts');
      // In the viewport and full-size but invisible: Chromium pauses off-screen or 0×0 frames.
      f.style.cssText = 'position:fixed; left:0; top:0; width:900px; height:700px; border:0; opacity:0; pointer-events:none; z-index:-1;';
      f.setAttribute('aria-hidden', 'true'); f.tabIndex = -1;
      f.src = '/preview/mermaid';
      MMD.frame = f;
      const timer = setTimeout(() => { MMD.failed = 'Mermaid did not load (offline?)'; reject(new Error(MMD.failed)); }, 20000);
      window.addEventListener('message', ev => {
        if (ev.source !== f.contentWindow || !ev.data?.oxideMermaid) return;
        const m = ev.data;
        if ('ready' in m) {
          clearTimeout(timer);
          if (m.ready) resolve(f); else { MMD.failed = m.error; reject(new Error(m.error)); }
          return;
        }
        const p = MMD.pending.get(m.id); if (!p) return;
        MMD.pending.delete(m.id);
        if (m.svg) p.resolve(m.svg); else p.reject(new Error(m.error || 'Diagram error'));
      });
      document.body.appendChild(f);
    });
    return MMD.ready;
  }
  async function mermaidSvg(code) {
    const theme = mermaidTheme();
    const key = mermaidKey(theme, code);
    if (MMD.cache.has(key)) return MMD.cache.get(key);
    const f = await mermaidWorker();
    const id = 'd' + (++MMD.seq);
    const svg = await new Promise((resolve, reject) => {
      MMD.pending.set(id, { resolve, reject });
      f.contentWindow.postMessage({ id, code, theme }, '*');
      setTimeout(() => {
        if (!MMD.pending.delete(id)) return;
        reject(new Error('Diagram took too long'));
        // A stuck render blocks every later one: start a fresh worker next time.
        MMD.frame?.remove(); MMD.frame = null; MMD.ready = null;
        for (const p of MMD.pending.values()) p.reject(new Error('Diagram took too long'));
        MMD.pending.clear();
      }, 15000);
    });
    MMD.cache.set(key, svg);
    return svg;
  }
  // Every colour is part of the key, so switching theme redraws diagrams in the new colours.
  const mermaidKey = (theme, code) => JSON.stringify(theme) + '|' + code;
  const svgDataUrl = svg => 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg);

  /** Fills every `.mmd[data-idx]` placeholder under `root` (done after each timeline render). */
  function renderMermaidIn(root) {
    (root || document).querySelectorAll('.mmd[data-idx]:not([data-done])').forEach(async el => {
      const code = COPY_STORE.get('code:' + el.dataset.idx);
      if (!code) return;
      el.dataset.done = '1';
      const out = el.querySelector('.mmd-out');
      try {
        const svg = await mermaidSvg(code);
        out.innerHTML = `<img src="${svgDataUrl(svg)}" alt="Diagram">`;
      } catch (e) {
        out.innerHTML = `<div class="muted" style="font-size:11px;">${esc(e.message)} — showing the code instead.</div><pre class="mono" style="font-size:11px; white-space:pre-wrap;">${esc(code)}</pre>`;
      }
    });
  }
  /** Theme changed: redraw every diagram on screen in the new colours. */
  function refreshDiagrams() {
    document.querySelectorAll('.mmd[data-idx]').forEach(el => el.removeAttribute('data-done'));
    renderMermaidIn(document);
    const t = PV.tabs[PV.active];
    if (PV.open && t && (t.kind === 'mermaid' || t.kind === 'md')) renderPreviewPane();
  }

  /** Fenced ```mermaid blocks render through here (called from renderMd). */
  function mermaidBlock(idx) {
    const code = COPY_STORE.get('code:' + idx) || '';
    const key = mermaidKey(mermaidTheme(), code);
    const cached = MMD.cache.get(key);
    return `<div class="mmd" data-idx="${idx}" ${cached ? 'data-done="1"' : ''}>
      <div class="code-head"><span>diagram</span><span class="row" style="gap:4px;">
        <button class="act" onclick="openMermaidLarge(${idx})"><span class="cap">Open large</span></button>
        <button class="act" onclick="copyCode(${idx}, this)"><span class="cap">Copy</span></button></span></div>
      <div class="mmd-out">${cached ? `<img src="${svgDataUrl(cached)}" alt="Diagram">` : '<div class="muted" style="font-size:11px; padding:8px;">Drawing…</div>'}</div>
    </div>`;
  }

  /* ---------- File chips under replies ---------- */
  const CHIP_RE = /(?:[A-Za-z]:[\\/]|\.{1,2}[\\/]|[\\/])?(?:[\w.\- ]*[\w-][\\/])*[\w.\-]+\.(?:html?|svg|png|jpe?g|gif|webp|pdf|docx?|pptx?|xlsx?|csv|tsv|md|odt|odp|ods)\b/gi;
  function filePathsIn(text) {
    const out = new Set();
    for (const m of String(text || '').matchAll(CHIP_RE)) {
      const before = text.slice(Math.max(0, m.index - 3), m.index);
      if (/:\/\/?$|\w$|@$/.test(before) && !/^[A-Za-z]:/.test(m[0])) continue; // URLs, emails, mid-word
      const p = m[0].trim();
      out.add(p);
      if (out.size >= 8) break;
    }
    return [...out];
  }
  function fileChips(paths) {
    if (!paths.length) return '';
    return `<div class="file-chips">${paths.map(p => `<button class="file-chip" onclick="openPreview(${jsArg(p)})" title="Preview ${esc(p)}">
      <span class="fc-ico">${{ html: '◧', image: '▣', pdf: '▤', md: '¶', csv: '▦', office: '▤' }[previewKind(p)] || '▢'}</span>${esc(baseName(p))}</button>`).join('')}</div>`;
  }

  /* ---------- Documents setup check (Settings → Assistants) ---------- */
  const PY_INSTALL = 'python -m pip install --user python-docx python-pptx openpyxl reportlab';
  async function loadPreviewCaps(force) {
    if (PV.caps && !force) return PV.caps;
    try { PV.caps = await api('/api/preview/capabilities'); } catch { PV.caps = null; }
    return PV.caps;
  }
  function docsMissing() {
    const c = PV.caps; if (!c) return false;
    return !c.python || ['docx', 'pptx', 'openpyxl', 'reportlab'].some(l => !c.python_libs?.[l]) || !c.libreoffice;
  }
  function renderDocsSetup() {
    const c = PV.caps;
    if (!c) return `<div class="box as-setup"><div class="muted">Checking what this PC can make…</div></div>`;
    const row = (ok, label, note) => `<div class="as-setup-row"><span class="${ok ? 'ok' : 'no'}">${ok ? '✓' : '○'}</span><span>${label}</span><span class="muted">${note || ''}</span></div>`;
    const lib = (k, name) => row(!!c.python_libs?.[k], name, c.python_libs?.[k] ? 'found' : 'missing');
    return `<div class="box as-setup">
      <div class="as-setup-title"><strong>Documents setup</strong><button class="act" onclick="loadPreviewCaps(true).then(()=>renderSettings())">↻ <span class="cap">Check again</span></button></div>
      <div class="muted" style="font-size:12px; margin-bottom:8px;">The Documents, Slides and Spreadsheet assistants write Word, PowerPoint, Excel and PDF files with Python. LibreOffice lets OXIDE preview them. OXIDE never installs anything by itself.</div>
      ${row(c.python, 'Python', c.python ? c.python_version : 'not found — get it from python.org')}
      ${c.python ? lib('docx', 'python-docx (Word)') + lib('pptx', 'python-pptx (PowerPoint)') + lib('openpyxl', 'openpyxl (Excel)') + lib('reportlab', 'reportlab (PDF)') : ''}
      ${row(c.libreoffice, 'LibreOffice', c.libreoffice ? 'found — Office files preview as PDF' : 'not found — libreoffice.org/download')}
      ${c.python && ['docx', 'pptx', 'openpyxl', 'reportlab'].some(l => !c.python_libs?.[l]) ? `
        <pre class="mono as-setup-cmd">${esc(PY_INSTALL)}</pre>
        <div class="row" style="gap:6px;">
          <button class="pill" onclick="navigator.clipboard.writeText(${jsArg(PY_INSTALL)}).then(()=>toast('Copied'))"><span class="cap">Copy install command</span></button>
          <button class="pill" onclick="sendToTerminal(${jsArg(PY_INSTALL)})" title="Types it into a terminal; you press Enter"><span class="cap">Run in terminal</span></button>
        </div>` : ''}
    </div>`;
  }

  // A chat switch drops the old chat's token and tabs.
  function previewOnChatChange() {
    const s = activeSession();
    if (PV.session && s?.id !== PV.session) { PV.token = null; PV.tabs = []; PV.active = -1; if (PV.open) closePreview(); PV.session = s?.id || null; }
  }
