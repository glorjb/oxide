// Run with `node --test "ui/test/*.test.js"`. No packages needed.
import test from 'node:test';
import assert from 'node:assert/strict';
import { html, raw, parseCsv, previewKind, filePathsIn, parseSlash, fillPrompt, encodeWav, relativeTo, errorSummary, titleFrom, groupOf } from '../js/util.js';
import { markdown } from '../js/markdown.js';
import { THEMES, contrast } from '../js/themes.js';

test('html escapes every value unless it is marked raw', () => {
  assert.equal(String(html`<p title="${'"><img onerror=1>'}">${'<b>&'}</p>`), '<p title="&quot;&gt;&lt;img onerror=1&gt;">&lt;b&gt;&amp;</p>');
  assert.equal(String(html`${raw('<i>')}${[html`<b>`, '<']}${null}${false}${0}`), '<i><b>&lt;0');
});

test('markdown never lets markup or script links through', () => {
  for (const bad of ['<script>alert(1)</script>', '<img src=x onerror=alert(1)>', '[x](javascript:alert(1))', '[x](JaVaScRiPt:alert(1))', '[x](data:text/html,<script>1</script>)', '![x](x" onerror="alert(1))', '`<img src=x onerror=1>`', '```html\n<script>1</script>\n```', '| <svg onload=1> |\n|---|\n| <svg onload=1> |', '[a](https://x.y/"onmouseover="alert(1))']) {
    const out = String(markdown(bad));
    assert.doesNotMatch(out, /<script|<svg on|<img[^>]*\sonerror|href="\s*(javascript|data):|"\s*onmouseover=/i, `${bad} -> ${out}`);
  }
});

test('markdown renders what agents write', () => {
  const out = String(markdown('# Title\n\nSome **bold**, `code` and a [link](https://example.com).\n\n- one\n  - nested\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```js\nconst x = 1;\n```'));
  for (const want of ['<h1', '<strong>bold</strong>', '<code>code</code>', 'href="https://example.com"', '<ul', 'nested', '<table', '<pre']) assert.ok(out.includes(want), `${want} missing in ${out}`);
});

test('csv handles quotes, line breaks and semicolons', () => {
  assert.deepEqual(parseCsv('a,b\n"1,5","say ""hi"""\r\n"two\nlines",x'), [['a', 'b'], ['1,5', 'say "hi"'], ['two\nlines', 'x']]);
  assert.deepEqual(parseCsv('a;b\n1,5;2'), [['a', 'b'], ['1,5', '2']]);
});

test('files in a reply are found, links are not', () => {
  const found = filePathsIn('Wrote report/summary.pdf and C:\\work\\a.html, see https://example.com/x.html');
  assert.ok(found.some(f => f.endsWith('summary.pdf')) && found.some(f => f.endsWith('a.html')), String(found));
  assert.ok(!found.some(f => f.includes('example.com')), String(found));
  assert.equal(previewKind('A.PNG'), 'image');
  assert.equal(previewKind('main.rs'), null);
});

test('small helpers', () => {
  assert.deepEqual(parseSlash('/Review the diff'), { name: 'review', args: 'the diff' });
  assert.equal(parseSlash('see /tmp'), null);
  assert.equal(fillPrompt('Fix $ARGUMENTS now', 'it'), 'Fix it now');
  assert.equal(encodeWav(new Float32Array(48000), 48000).byteLength ?? encodeWav(new Float32Array(48000), 48000).size, 44 + 32000);
  assert.equal(relativeTo('C:\\a\\b', 'c:/a/b/src/x.js').replace(/\\/g, '/'), 'src/x.js');
  assert.match(errorSummary('noise\nError: quota reached\nmore'), /quota reached/);
  assert.equal(titleFrom('## Look at README.md.\nthanks'), 'Look at README.md');
  assert.ok(titleFrom('word '.repeat(40)).length <= 49);
  assert.equal(groupOf({ updated_at: new Date().toISOString() }, 'date').key, 'today');
});

test('every colour scheme is readable', () => {
  const low = [];
  for (const [id, theme] of Object.entries(THEMES)) for (const { name, v } of theme.schemes) {
    const need = (a, b, min) => { const c = contrast(v[a], v[b]); if (c < min) low.push(`${id}/${name} ${a} on ${b}: ${c.toFixed(2)}`); };
    for (const surface of ['--bg', '--content', '--sidebar', '--card']) { need('--fg', surface, 7); need('--muted', surface, 4.5); }
    need('--primary-fg', '--primary', 4.5);
    need('--primary', '--content', 3);
  }
  assert.deepEqual(low, []);
});
