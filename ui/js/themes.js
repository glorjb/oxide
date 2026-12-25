// Colour themes as plain data. Every surface in app.css uses only these tokens.
export const THEMES = {
  temper: { backdrop: 'none',
    name: 'Temper', desc: 'Steel and the colours it turns when heated',
    schemes: [
      { name: 'Straw', dot: '#e3b75c', v: { '--bg':'#1a1f22','--content':'#1f2528','--sidebar':'#1a1f22','--card':'#283034','--border':'#39434a','--fg':'#e7ecee','--muted':'#9aa7ad','--primary':'#e3b75c','--primary-fg':'#1d1708' } },
      { name: 'Violet', dot: '#b79bd9', v: { '--bg':'#1d1d24','--content':'#22222a','--sidebar':'#1d1d24','--card':'#2c2c36','--border':'#3f3f4c','--fg':'#ecebf1','--muted':'#a5a3b3','--primary':'#b79bd9','--primary-fg':'#1a1226' } },
      { name: 'Daylight', dot: '#2c6496', v: { '--bg':'#e3e8ea','--content':'#f3f5f6','--sidebar':'#e3e8ea','--card':'#ffffff','--border':'#c3ccd1','--fg':'#1b2429','--muted':'#55646c','--primary':'#2c6496','--primary-fg':'#ffffff' } }
    ]
  },
  carbon: { backdrop: 'dots',
    name: 'Carbon', desc: 'Black with one sharp accent',
    schemes: [
      { name: 'Acid Lime', dot: '#c8ff00', v: { '--bg':'#09090b','--content':'#0c0c0f','--sidebar':'#09090b','--card':'#121216','--border':'#242429','--fg':'#f4f4f5','--muted':'#7e7e8a','--primary':'#c8ff00','--primary-fg':'#09090b' } },
      { name: 'Ice Cyan',  dot: '#38bdf8', v: { '--bg':'#080b10','--content':'#0b1017','--sidebar':'#080b10','--card':'#111824','--border':'#213044','--fg':'#f0f6fc','--muted':'#7c8fa6','--primary':'#38bdf8','--primary-fg':'#04121c' } },
      { name: 'Crimson',   dot: '#ff3355', v: { '--bg':'#0b0809','--content':'#100b0d','--sidebar':'#0b0809','--card':'#171013','--border':'#332026','--fg':'#f7eff1','--muted':'#997a82','--primary':'#ff3355','--primary-fg':'#170207' } }
    ]
  },
  dither: { backdrop: 'dither',
    name: '1-bit', desc: 'Two colours, like an early Mac',
    schemes: [
      { name: 'Cream Ink', dot: '#f4f1e6', v: { '--bg':'#f4f1e6','--content':'#f4f1e6','--sidebar':'#f4f1e6','--card':'#f4f1e6','--border':'#111111','--fg':'#111111','--muted':'#4a4840','--primary':'#111111','--primary-fg':'#f4f1e6' } },
      { name: 'Inverse',   dot: '#111111', v: { '--bg':'#0d0d0d','--content':'#0d0d0d','--sidebar':'#0d0d0d','--card':'#151515','--border':'#f2f0e8','--fg':'#f2f0e8','--muted':'#a6a39a','--primary':'#f2f0e8','--primary-fg':'#0d0d0d' } },
      { name: 'DMG Olive', dot: '#cad4a5', v: { '--bg':'#cad4a5','--content':'#cad4a5','--sidebar':'#c0ca9b','--card':'#d2dcb0','--border':'#182410','--fg':'#182410','--muted':'#3d4f2e','--primary':'#182410','--primary-fg':'#cad4a5' } }
    ]
  },
  ascii: { backdrop: 'ascii',
    name: 'Terminal', desc: 'Monospace and dashed lines',
    schemes: [
      { name: 'Amber',    dot: '#ffb000', v: { '--bg':'#060606','--content':'#060606','--sidebar':'#060606','--card':'#0c0c0c','--border':'#3a3528','--fg':'#e5dcc5','--muted':'#8a7f68','--primary':'#ffb000','--primary-fg':'#060606' } },
      { name: 'VT100',    dot: '#4ade80', v: { '--bg':'#050806','--content':'#050806','--sidebar':'#050806','--card':'#0a100c','--border':'#1e3a29','--fg':'#d1fae5','--muted':'#6b9e80','--primary':'#4ade80','--primary-fg':'#050806' } },
      { name: 'Monolith', dot: '#e5e5e5', v: { '--bg':'#060606','--content':'#060606','--sidebar':'#060606','--card':'#0e0e0e','--border':'#363636','--fg':'#e5e5e5','--muted':'#888888','--primary':'#e5e5e5','--primary-fg':'#060606' } }
    ]
  },
  swiss_dark: { backdrop: 'dots',
    name: 'Swiss dark', desc: 'Charcoal with signal orange',
    schemes: [
      { name: 'Signal Orange', dot: '#ff4f00', v: { '--bg':'#141413','--content':'#181816','--sidebar':'#121211','--card':'#1e1d1b','--border':'#302e2a','--fg':'#f2f0ea','--muted':'#8e8a80','--primary':'#ff4f00','--primary-fg':'#1a0800' } },
      { name: 'Klein Blue',    dot: '#3b82f6', v: { '--bg':'#121418','--content':'#16191f','--sidebar':'#101216','--card':'#1c2028','--border':'#2d3340','--fg':'#eff2f7','--muted':'#848d9e','--primary':'#3b82f6','--primary-fg':'#050d1c' } },
      { name: 'Braun Olive',   dot: '#84cc16', v: { '--bg':'#141512','--content':'#181915','--sidebar':'#121310','--card':'#1f201b','--border':'#31332a','--fg':'#f1f2ec','--muted':'#8b8e80','--primary':'#84cc16','--primary-fg':'#111408' } }
    ]
  },
  swiss: { backdrop: 'dots',
    name: 'Swiss light', desc: 'Paper with signal orange',
    schemes: [
      { name: 'Signal Orange', dot: '#ff4f00', v: { '--bg':'#f1f0eb','--content':'#f7f6f2','--sidebar':'#e9e7e0','--card':'#ffffff','--border':'#cbc8be','--fg':'#141413','--muted':'#68655e','--primary':'#ff4f00','--primary-fg':'#1a0800' } },
      { name: 'Klein Blue',    dot: '#0047ff', v: { '--bg':'#f0f2f5','--content':'#f7f8fa','--sidebar':'#e6e9ef','--card':'#ffffff','--border':'#c5ccd8','--fg':'#10131a','--muted':'#5c6578','--primary':'#0047ff','--primary-fg':'#ffffff' } },
      { name: 'Braun Olive',   dot: '#4d7c0f', v: { '--bg':'#f1f1ec','--content':'#f8f8f3','--sidebar':'#e7e7df','--card':'#ffffff','--border':'#c7c7ba','--fg':'#161712','--muted':'#666859','--primary':'#4d7c0f','--primary-fg':'#ffffff' } }
    ]
  },
  crt: { backdrop: 'scope',
    name: 'Phosphor', desc: 'A cathode-ray screen',
    schemes: [
      { name: 'P1 Green', dot: '#33ff66', v: { '--bg':'#050a06','--content':'#070d08','--sidebar':'#050a06','--card':'#0a140c','--border':'#183a20','--fg':'#b8f7c4','--muted':'#4c8c59','--primary':'#33ff66','--primary-fg':'#031206' } },
      { name: 'P3 Amber', dot: '#ffb000', v: { '--bg':'#0a0702','--content':'#0f0b04','--sidebar':'#0a0702','--card':'#140f05','--border':'#3d2c0d','--fg':'#ffe2a8','--muted':'#b3842f','--primary':'#ffb000','--primary-fg':'#0a0702' } },
      { name: 'P4 Cyan',  dot: '#5eead4', v: { '--bg':'#040a0a','--content':'#060f0f','--sidebar':'#040a0a','--card':'#091616','--border':'#153a36','--fg':'#ccfbf1','--muted':'#458a80','--primary':'#5eead4','--primary-fg':'#040a0a' } }
    ]
  },
  blueprint: { backdrop: 'grid',
    name: 'Blueprint', desc: 'A drafting table',
    schemes: [
      { name: 'Cyan CAD',   dot: '#5ce1e6', v: { '--bg':'#0b192c','--content':'#0d1f36','--sidebar':'#091526','--card':'#112642','--border':'#254873','--fg':'#e6f2ff','--muted':'#7ba3cf','--primary':'#5ce1e6','--primary-fg':'#071324' } },
      { name: 'Arch White', dot: '#ffffff', v: { '--bg':'#0d1f3a','--content':'#102546','--sidebar':'#09172d','--card':'#132b4f','--border':'#2b5182','--fg':'#ffffff','--muted':'#8cb1de','--primary':'#ffffff','--primary-fg':'#0b192c' } },
      { name: 'Draft Gold', dot: '#fbbf24', v: { '--bg':'#0c1829','--content':'#0f1e33','--sidebar':'#091220','--card':'#12233b','--border':'#25436b','--fg':'#f1f5f9','--muted':'#7a96ba','--primary':'#fbbf24','--primary-fg':'#0c1829' } }
    ]
  }
};

/** Themes from ~/.oxide/themes/*.toml give three colours; the other tokens are mixed from them. */
export function externalTheme(t) {
  return {
    name: t.name, desc: t.description || 'From your themes folder', backdrop: 'none', external: true,
    schemes: (t.schemes || []).map(s => {
      const mix = (n, w = s.foreground) => `color-mix(in srgb, ${w} ${n}%, ${s.background})`;
      return { name: s.name, dot: s.accent, v: {
        '--bg': s.background, '--content': mix(2), '--sidebar': s.background, '--card': mix(7), '--border': mix(20),
        '--fg': s.foreground, '--muted': mix(62), '--primary': s.accent, '--primary-fg': s.background } };
    }),
  };
}

/** Relative luminance of #rrggbb, to tell light schemes from dark ones. */
export function luminance(hex) {
  const m = /^#([0-9a-f]{6})$/i.exec(hex || '');
  if (!m) return 0;
  const c = [0, 2, 4].map(i => parseInt(m[1].slice(i, i + 2), 16) / 255).map(v => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}
export const contrast = (a, b) => {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};
