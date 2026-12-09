  /* ---------- Markdown + syntax highlighting (no dependencies) ---------- */
  let codeBlockSeq = 0;
  const KEYWORDS = new Set(('as async await break case catch class const continue crate def default del do dyn elif else enum export extends ' +
    'false fn for from func function go if impl import in interface let loop match mod move mut new nil none null or package pass ' +
    'pub raise ref return self Self static struct super switch this throw trait true try type typeof undefined unsafe use var void ' +
    'where while with yield echo fi then esac done local readonly SELECT FROM WHERE INSERT UPDATE DELETE JOIN True False None').split(' '));

  function highlight(code, lang) {
    const l = (lang || '').toLowerCase();
    const hashComments = /^(py|python|sh|bash|zsh|shell|ps1|powershell|toml|yaml|yml|rb|ruby|r|make|dockerfile)$/.test(l);
    const re = hashComments
      ? /(#[^\n]*)|("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`)|\b(\d+(?:\.\d+)?)\b|\b([A-Za-z_][\w]*)(?=\s*\()|\b([A-Za-z_]\w*)\b/g
      : /(\/\/[^\n]*|\/\*[\s\S]*?\*\/|<!--[\s\S]*?-->)|("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`)|\b(\d+(?:\.\d+)?)\b|\b([A-Za-z_][\w]*)(?=\s*[(!])|\b([A-Za-z_]\w*)\b/g;
    let out = '', last = 0, m;
    while ((m = re.exec(code))) {
      out += esc(code.slice(last, m.index));
      const [tok, comment, str, num, fn, word] = m;
      if (comment) out += `<span class="tk-c">${esc(comment)}</span>`;
      else if (str) out += `<span class="tk-s">${esc(str)}</span>`;
      else if (num) out += `<span class="tk-n">${esc(num)}</span>`;
      else if (fn) out += KEYWORDS.has(fn) ? `<span class="tk-k">${esc(fn)}</span>` : `<span class="tk-f">${esc(fn)}</span>`;
      else if (word) out += KEYWORDS.has(word) ? `<span class="tk-k">${esc(word)}</span>` : esc(word);
      else out += esc(tok);
      last = m.index + tok.length;
    }
    return out + esc(code.slice(last));
  }

  function inlineMd(text) {
    // `text` is raw; escape first, then add inline markup.
    return esc(text)
      .replace(/`([^`]+)`/g, '<code class="md-code">$1</code>')
      .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
      .replace(/(^|[\s(])\*([^*\s][^*]*)\*(?=[\s).,!?:;]|$)/g, '$1<em>$2</em>')
      .replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, '<a href="$2" target="_blank" rel="noopener noreferrer">$1</a>');
  }

  function renderBlocks(text) {
    const lines = text.split('\n');
    let html = '', para = [], list = null;
    const flushPara = () => { if (para.length) { html += `<p>${para.map(inlineMd).join('<br/>')}</p>`; para = []; } };
    const flushList = () => { if (list) { html += `<${list.tag}>${list.items.map(i => `<li>${inlineMd(i)}</li>`).join('')}</${list.tag}>`; list = null; } };
    const cells = l => l.trim().replace(/^\|/, '').replace(/\|$/, '').split('|').map(c => c.trim());
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      let m;
      if (!line.trim()) { flushPara(); flushList(); continue; }
      // GitHub table: header row, then a |---|:---:| separator row.
      if (/^\s*\|.*\|\s*$/.test(line) && /^\s*\|?\s*:?-{2,}/.test(lines[i + 1] || '')) {
        flushPara(); flushList();
        const head = cells(line);
        const rows = [];
        i += 2;
        while (i < lines.length && /^\s*\|.*\|\s*$/.test(lines[i])) rows.push(cells(lines[i++]));
        i--;
        html += `<div class="tbl"><table><thead><tr>${head.map(c => `<th>${inlineMd(c)}</th>`).join('')}</tr></thead><tbody>${rows.map(r => `<tr>${r.map(c => `<td>${inlineMd(c)}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
        continue;
      }
      if ((m = line.match(/^(#{1,3})\s+(.*)$/))) { flushPara(); flushList(); html += `<h${m[1].length}>${inlineMd(m[2])}</h${m[1].length}>`; continue; }
      if ((m = line.match(/^\s*[-*•]\s+(.*)$/))) { flushPara(); if (list?.tag !== 'ul') { flushList(); list = { tag: 'ul', items: [] }; } list.items.push(m[1]); continue; }
      if ((m = line.match(/^\s*\d+[.)]\s+(.*)$/))) { flushPara(); if (list?.tag !== 'ol') { flushList(); list = { tag: 'ol', items: [] }; } list.items.push(m[1]); continue; }
      if ((m = line.match(/^>\s?(.*)$/))) { flushPara(); flushList(); html += `<blockquote>${inlineMd(m[1])}</blockquote>`; continue; }
      flushList(); para.push(line);
    }
    flushPara(); flushList();
    return html;
  }

  function renderMd(raw) {
    const src = String(raw ?? '');
    let html = '', last = 0, m;
    // Fenced blocks; an unterminated fence (still streaming) runs to the end.
    const fence = /```([\w+#.-]*)[^\n]*\n([\s\S]*?)(?:```|$)/g;
    while ((m = fence.exec(src))) {
      html += renderBlocks(src.slice(last, m.index));
      const lang = m[1] || '';
      const code = m[2].replace(/\n$/, '');
      const idx = ++codeBlockSeq;
      COPY_STORE.set('code:' + idx, code);
      const shellish = /^(sh|bash|zsh|shell|console|powershell|pwsh|ps1?|cmd|bat)$/i.test(lang);
      // A finished ```mermaid block is drawn (still-streaming ones stay code until the fence closes).
      if (/^mermaid$/i.test(lang) && m[0].lastIndexOf('```') > 0 && typeof mermaidBlock === 'function') {
        html += mermaidBlock(idx);
        last = m.index + m[0].length;
        continue;
      }
      html += `<div class="code"><div class="code-head"><span>${esc(lang || 'code')}</span><span class="row" style="gap:4px;">${shellish ? `<button class="act" onclick="runCodeInTerm(${idx})" title="Paste into the terminal (you press Enter)">▶ TERM</button>` : ''}<button class="act" onclick="copyCode(${idx}, this)">COPY</button></span></div><pre>${highlight(code, lang)}</pre></div>`;
      last = m.index + m[0].length;
      if (m[0].length === 0) break;
    }
    html += renderBlocks(src.slice(last));
    return html;
  }

  const CMD_ITEMS = [
    { label: 'NEW SESSION', hint: '^N', run: () => createNewSession() },
    { label: 'IMPORT CHATS (CLAUDE, CODEX, ANTIGRAVITY…)', hint: 'IMPORT', run: () => openImport() },
    { label: 'GROUP CHATS BY APP', hint: 'GROUP', run: () => setGroupBy('app') },
    { label: 'GROUP CHATS BY PROJECT FOLDER', hint: 'GROUP', run: () => setGroupBy('project') },
    { label: 'GROUP CHATS BY CUSTOM GROUP', hint: 'GROUP', run: () => setGroupBy('custom') },
    { label: 'UNGROUPED (RECENT FIRST)', hint: 'GROUP', run: () => setGroupBy('recent') },
    { label: 'SWITCH TO SIMPLE MODE', hint: 'Ctrl+\\', run: () => setUiMode('simple') },
    { label: 'SWITCH TO PRO MODE', hint: 'Ctrl+\\', run: () => setUiMode('pro') },
    { label: 'SEARCH CHATS', hint: '^F', run: () => { const f = document.getElementById('fleet-search'); f.focus(); } },
    { label: 'TOGGLE CHAT LIST', hint: '^B', run: () => toggleRail('left') },
    { label: 'USAGE & RESETS', hint: 'USAGE', run: () => document.getElementById('top-quota-pill').click() },
    { label: 'OPEN PROJECT FOLDER', hint: 'DIR', run: () => pickProjectFolder() },
    { label: 'ATTACH FILES TO PROMPT', hint: 'FILE', run: () => pickAttachmentFiles() },
    { label: 'INSPECTOR -> CHANGED FILES & DIFF', hint: 'DIFF', run: () => setInspector('diff') },
    { label: 'AGENT BROWSER (WEB)', hint: 'WEB', run: () => { if (state.uiMode === 'simple') setUiMode('pro'); setInspector('web'); } },
    { label: 'OPEN MY /COMMANDS FOLDER (~/.oxide/prompts)', hint: '/', run: async () => { await loadSlashPrompts(true); openPromptsFolder(); } },
    { label: 'SPLIT VIEW: OPEN THE PREVIOUS CHAT ON THE RIGHT', hint: '◫', run: () => { const other = [...state.sessions].filter(x => x.id !== state.activeId && !x.archived).sort((a, b) => String(b.updated_at).localeCompare(String(a.updated_at)))[0]; if (other) openSplit(other.id); else toast('No other chat to open'); } },
    { label: 'SPLIT VIEW: CLOSE', hint: '◫', run: () => closeSplit() },
    { label: 'TERMINAL (REAL SHELL)', hint: 'TERM', run: () => { if (state.uiMode === 'simple') setUiMode('pro'); setInspector('term'); } },
    { label: 'NEW TERMINAL', hint: 'TERM', run: async () => { if (state.uiMode === 'simple') setUiMode('pro'); await newTerminal(); setInspector('term'); } },
    { label: 'EXPORT MARKDOWN SESSION REPORT', hint: 'MD', run: () => exportReport() },
    { label: 'CONFIG -> LINKED 5h / WEEKLY LIMITS', hint: 'CFG', run: () => openSettings('usage') },
    { label: 'THEME -> 1-BIT DITHER', hint: 'THEME', run: () => setTheme('dither') },
    { label: 'THEME -> ASCII // TUI', hint: 'THEME', run: () => setTheme('ascii') },
    { label: 'THEME -> SWISS', hint: 'THEME', run: () => setTheme('swiss') },
    { label: 'THEME -> PHOSPHOR CRT', hint: 'THEME', run: () => setTheme('crt') },
    { label: 'EMERGENCY HALT PC CONTROL', hint: 'HALT', run: () => haltPcControl() }
  ];

  function openCmd() {
    document.getElementById('cmd-overlay').classList.add('open');
    const inp = document.getElementById('cmd-input');
    inp.value = '';
    renderCmdList('');
    setTimeout(() => inp.focus(), 15);
  }
  function closeCmd() { document.getElementById('cmd-overlay').classList.remove('open'); }
  function renderCmdList(q) {
    const list = document.getElementById('cmd-list');
    const matches = CMD_ITEMS.filter(c => c.label.toLowerCase().includes(q.toLowerCase()));
    list.innerHTML = matches.map(c => `
      <button class="session-btn" style="display:flex; justify-content:space-between; margin-bottom:2px;" onclick="closeCmd(); CMD_ITEMS[${CMD_ITEMS.indexOf(c)}].run();">
        <span>${c.label}</span><span class="muted">${c.hint}</span>
      </button>
    `).join('') || '<div class="muted" style="padding:10px;">No matching commands</div>';
  }

  /* ===== LIVE SPINNER + DECOUPLED REACTIVE CANVAS BACKDROP ===== */
  const BRAILLE = ['⠋','⠙','⠹','⠸','⠼','⠴','⠦','⠧','⠇','⠏'];
  let brailleIdx = 0, liveElapsed = 0;
  setInterval(() => {
    brailleIdx = (brailleIdx + 1) % BRAILLE.length;
    document.querySelectorAll('.live-braille').forEach(el => { el.textContent = BRAILLE[brailleIdx]; });
    const s = activeSession();
    if (s && (s.status === 'thinking' || s.status === 'running')) {
      liveElapsed += 0.1;
      document.querySelectorAll('.live-timer').forEach(el => { el.textContent = liveElapsed.toFixed(1) + 's'; });
    } else {
      liveElapsed = 0;
    }
  }, 100);

  const cvs = document.getElementById('bg-canvas'), ctx = cvs.getContext('2d');
  let mx = -999, my = -999, sx = 400, sy = 300, tm = 0;
  const ripples = [];
  const BAYER = [[0,8,2,10],[12,4,14,6],[3,11,1,9],[15,7,13,5]];
  const STARS = Array.from({ length: 70 }, () => ({ x: Math.random(), y: Math.random(), z: Math.random() * 0.8 + 0.2 }));
  /* Simple mode (and reduced-motion systems) get a still backdrop: one frame, redrawn
     only on resize, theme or mode change. "Motion in Simple" in Settings turns it back on. */
  let backdropDirty = true;
  const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)');
  function requestBackdropFrame() { backdropDirty = true; }
  function backdropStill() { return (state.uiMode === 'simple' && !state.simpleMotion) || reduceMotion.matches; }
  reduceMotion.addEventListener?.('change', requestBackdropFrame);
  function resize() { backdropDirty = true; const d = Math.min(devicePixelRatio || 1, 2); cvs.width = innerWidth * d; cvs.height = innerHeight * d; ctx.setTransform(d, 0, 0, d, 0, 0); }
  addEventListener('resize', resize);
  addEventListener('mousemove', e => { mx = e.clientX; my = e.clientY; });
  addEventListener('mousedown', e => { ripples.push({ x: e.clientX, y: e.clientY, r: 4, a: 0.35 }); if (ripples.length > 6) ripples.shift(); });
  addEventListener('keydown', e => {
    // Keys typed into a terminal belong to the shell (Ctrl+F, Ctrl+B, Esc in vim…).
    if (e.target?.closest?.('.xterm')) return;
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'n') { e.preventDefault(); createNewSession(); }
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); openCmd(); }
    if ((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key.toLowerCase() === 'f') {
      e.preventDefault();
      if (state.leftCollapsed) toggleRail('left');
      const f = document.getElementById('fleet-search'); f.focus(); f.select();
    }
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'b') { e.preventDefault(); toggleRail(e.altKey ? 'right' : 'left'); }
    if ((e.metaKey || e.ctrlKey) && e.key === '\\') { e.preventDefault(); setUiMode(state.uiMode === 'simple' ? 'pro' : 'simple'); }
    if (e.key === 'Escape') {
      const overlayOpen = document.querySelector('.cmd-overlay.open') || state.usageOpen;
      closeCmd(); closeDeleteModal(); closeUsagePopover(); closeImport(); closeGroupModal();
      const s = activeSession();
      if (!overlayOpen && !state.editingEntry && s && (s.status === 'thinking' || s.status === 'running')) stopActiveSession();
    }
  });

  function tok(n) { return getComputedStyle(document.getElementById('app')).getPropertyValue(n).trim() || '#888'; }

  function loop() {
    if (backdropStill()) {
      if (!backdropDirty) { requestAnimationFrame(loop); return; }
      backdropDirty = false;
      mx = -999; ripples.length = 0;
    }
    const w = innerWidth, h = innerHeight;
    ctx.clearRect(0, 0, w, h);
    let mode = state.backdropMode;
    if (mode === 'auto') {
      mode = state.theme === 'dither' ? 'dither' : state.theme === 'ascii' ? 'ascii' : state.theme === 'crt' ? 'oscilloscope' : state.theme === 'blueprint' ? 'radar' : 'dots';
    }
    if (mode !== 'off') {
      const thinking = activeSession()?.status === 'thinking';
      tm += 0.016 * (thinking ? 2.4 : 1);
      if (mx > -500) { sx += (mx - sx) * 0.12; sy += (my - sy) * 0.12; }
      const primary = tok('--primary'), fg = tok('--fg'), muted = tok('--muted');

      if (mode === 'dither') {
        ctx.fillStyle = fg;
        for (let y = 0; y < h; y += 10) for (let x = 0; x < w; x += 10) {
          const d = Math.hypot(x - sx, y - sy);
          const lvl = 0.18 + (Math.sin(x * 0.012 + tm) + Math.cos(y * 0.012 - tm * 0.7)) * 0.07 + (d < 180 ? (1 - d / 180) * 0.5 : 0);
          if (lvl > (BAYER[(y / 10) & 3][(x / 10) & 3] + 0.5) / 16) { ctx.globalAlpha = d < 180 ? 0.14 : 0.06; ctx.fillRect(x, y, 3, 3); }
        }
      } else if (mode === 'ascii') {
        const g = ['.', ':', '+', '-', '░', '·'];
        ctx.font = '11px monospace';
        for (let y = 28; y < h; y += 28) for (let x = 28; x < w; x += 28) {
          const d = Math.hypot(x - sx, y - sy);
          ctx.fillStyle = d < 150 ? primary : muted;
          ctx.globalAlpha = d < 150 ? 0.24 : 0.08;
          ctx.fillText(g[Math.abs(Math.floor(Math.sin(x * 0.03 + tm) * 4 + Math.cos(y * 0.03 - tm) * 4)) % g.length], x, y);
        }
      } else if (mode === 'topo') {
        ctx.strokeStyle = primary; ctx.lineWidth = 1;
        for (let i = 0; i < 6; i++) {
          ctx.globalAlpha = 0.09; ctx.beginPath();
          for (let x = 0; x <= w; x += 16) {
            const y = h * (0.2 + i * 0.13) + Math.sin(x * 0.008 + tm + i) * 24 + Math.cos(x * 0.004 - tm * 0.6) * 14;
            if (x === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
          }
          ctx.stroke();
        }
      } else if (mode === 'oscilloscope') {
        ctx.strokeStyle = primary; ctx.lineWidth = 1.3; ctx.globalAlpha = thinking ? 0.22 : 0.09;
        ctx.beginPath();
        for (let x = 0; x < w; x += 6) {
          const y = h - 90 + Math.sin(x * 0.02 + tm * 4) * (thinking ? 18 : 6) * Math.cos(x * 0.005 - tm);
          if (x === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
        }
        ctx.stroke();
      } else if (mode === 'radar') {
        ctx.strokeStyle = primary; ctx.lineWidth = 1;
        if (mx > -500) {
          ctx.globalAlpha = 0.14; ctx.beginPath(); ctx.moveTo(sx, 0); ctx.lineTo(sx, h); ctx.moveTo(0, sy); ctx.lineTo(w, sy); ctx.stroke();
          ctx.globalAlpha = 0.35; ctx.fillStyle = primary; ctx.font = '10px monospace'; ctx.fillText(`X:${Math.round(sx)} Y:${Math.round(sy)}`, sx + 8, sy - 6);
        }
      } else if (mode === 'starfield') {
        ctx.fillStyle = primary;
        for (const st of STARS) {
          st.x = (st.x + 0.0004 * st.z * (thinking ? 3 : 1)) % 1;
          ctx.globalAlpha = 0.15 + st.z * 0.25;
          ctx.fillRect(st.x * w, st.y * h, st.z * 2.2, st.z * 2.2);
        }
      } else {
        for (let y = 28; y < h; y += 28) for (let x = 28; x < w; x += 28) {
          const d = Math.hypot(x - sx, y - sy), near = d < 170 ? (1 - d / 170) : 0;
          ctx.fillStyle = near > 0.25 ? primary : muted;
          ctx.globalAlpha = near > 0 ? 0.08 + near * 0.26 : 0.07;
          ctx.beginPath(); ctx.arc(x, y, 1 + near * 1.2, 0, Math.PI * 2); ctx.fill();
        }
      }
      for (let i = ripples.length - 1; i >= 0; i--) {
        const rp = ripples[i];
        rp.r += 5.5;
        rp.a *= 0.93;
        if (rp.a < 0.01) { ripples.splice(i, 1); continue; }
        ctx.strokeStyle = primary;
        ctx.lineWidth = 1.2;
        ctx.globalAlpha = rp.a;
        ctx.beginPath();
        ctx.arc(rp.x, rp.y, rp.r, 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.globalAlpha = 1;
    }
    requestAnimationFrame(loop);
  }

  resize();
  bootstrap();
  requestAnimationFrame(loop);
