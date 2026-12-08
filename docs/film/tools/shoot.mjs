// Captures OXIDE screens at 1920x1080 @2x from the demo daemon.
// node shoot.mjs name1 name2 ...   (no args = all)
import { launch, sleep } from './cdp.mjs';
import { readFileSync, mkdirSync } from 'node:fs';

const OUT = 'C:/oxide-demo/film/shots';
mkdirSync(OUT, { recursive: true });
const st = JSON.parse(readFileSync('C:/oxide-demo/film/out/stage.json', 'utf8'));
const b = await launch({ port: 9334 });
await b.goto('http://localhost:4098/');
await sleep(2500);

const ui = (js) => b.eval(`(async () => { ${js} })()`);
const base = async (theme = 'swiss_dark', scheme = 0) => {
  await ui(`
    localStorage.clear();
    setUiMode('pro'); state.leftCollapsed = false; state.rightCollapsed = false; applyLayout();
    if (state.settingsOpen) toggleSettings();
    setTheme(${JSON.stringify(theme)}, ${scheme});
    if (state.usageOpen) closeUsagePopover();
    { const i = document.getElementById('prompt-input'); i.value = ''; i.dispatchEvent(new Event('input', { bubbles: true })); i.blur(); }
    if (typeof closeSlash === 'function') closeSlash();
  `);
  await sleep(400);
};
const open = (id, tab) => ui(`await selectSession(${JSON.stringify(id)}); ${tab ? `setInspector(${JSON.stringify(tab)});` : ''}`);

const SHOTS = {
  async hero() { await base(); await open(st.forecast, 'diff'); await sleep(1500); await ui(`document.querySelector('#timeline, .timeline, main .scroll')?.scrollTo?.(0, 1e6)`); await sleep(500); },
  async gate() { await base(); await open(st.browser, 'web'); await sleep(1500); },
  async approved() { await base(); await open(st.browser, 'web'); await sleep(2500); },
  async web() { await base(); await open(st.browser, 'web'); await sleep(2500); },
  async term() { await base(); await open(st.browser, 'term'); await sleep(2500); },
  async split() { await base(); await open(st.forecast); await sleep(800); await ui(`openSplit(${JSON.stringify(st.tests)})`); await sleep(1800); },
  async review() { await base(); await open(st.review, 'files'); await sleep(1500); },
  async tests() { await base(); await open(st.tests, 'diff'); await sleep(1500); },
  async usage() { await base(); await open(st.forecast); await sleep(500); await ui(`toggleUsagePopover({ stopPropagation(){}, currentTarget: document.querySelector('[title="Subscription usage & resets"]'), target: document.querySelector('[title="Subscription usage & resets"]') })`); await sleep(1200); },
  async slash() { await base(); await open(st.forecast); const el = 'document.getElementById("prompt-input")'; await ui(`const i=${el}; i.focus(); i.value='/'; i.dispatchEvent(new Event('input',{bubbles:true}));`); await sleep(900); },
  async simple() { await base(); await ui(`setUiMode('simple')`); await open(st.forecast); await sleep(1200); },
};
const THEMES = ['swiss_dark', 'swiss', 'carbon', 'dither', 'ascii', 'crt', 'blueprint'];
for (const t of THEMES) SHOTS['theme-' + t] = async () => { await base(t); await open(st.forecast, 'diff'); await sleep(1500); };

const want = process.argv.slice(2);
for (const [name, fn] of Object.entries(SHOTS)) {
  if (want.length ? !want.includes(name) : name === 'gate') continue;
  try { await fn(); await ui(`clearTimeout(window._t); document.getElementById('toast')?.classList.remove('show')`); await sleep(450); await b.shot(`${OUT}/${name}.png`); console.log('shot', name); }
  catch (e) { console.log('FAILED', name, e.message.slice(0, 300)); }
}
b.close();
process.exit(0);
