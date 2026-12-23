'use strict';

// The theme (the setting "Appearance"; its colours are a block in app.css) and the accent colour
// chosen for it. Loaded in the head right after the styles, so the first thing drawn already has
// the right colours: the app sets window.LECTOSCAN_APPEARANCE and window.LECTOSCAN_ACCENT when it
// makes the window (src-tauri/src/appearance.rs). A change arrives as `appearance-changed` or
// `accent-changed` and is kept for this window's reloads (switching the language), which run the
// app's script unchanged.
// "system" is light or black by the web view's own preference, live; the app gives it the window's.
//
// An accent of one's own changes the hue of the colours a theme lists in --accented, each keeping
// its brightness (the luminance of WCAG): so whatever is chosen, the contrast stays the theme's.
{
  const root = document.documentElement;
  const light = window.matchMedia('(prefers-color-scheme: light)');
  const kept = (key, first) => sessionStorage.getItem(key) ?? first;
  let choice = kept('lectoscan.appearance', window.LECTOSCAN_APPEARANCE || 'black');
  let accent = kept('lectoscan.accent', window.LECTOSCAN_ACCENT || '');
  let shown = null;
  let painted = [];

  // red, green and blue from 0 to 1, linear, and back to 0 to 255
  const linear = (v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  const byte = (v) => Math.round(255 * (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055));
  const luminance = ([r, g, b]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;

  // OKLab (public domain): the chroma and hue of a linear colour, and back
  const chromaHue = ([r, g, b]) => {
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    const x = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    const y = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    return [Math.hypot(x, y), Math.atan2(y, x)];
  };
  const colourOf = (light, chroma, hue) => {
    const x = chroma * Math.cos(hue), y = chroma * Math.sin(hue);
    const l = (light + 0.3963377774 * x + 0.2158037573 * y) ** 3;
    const m = (light - 0.1055613458 * x - 0.0638541728 * y) ** 3;
    const s = (light - 0.0894841775 * x - 1.291485548 * y) ** 3;
    return [
      4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
      -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
      -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    ];
  };
  // the largest value from 0 to `top` for which `ok` holds (it holds up to some value)
  const last = (top, ok) => {
    if (ok(top)) return top;
    let low = 0, high = top;
    for (let i = 0; i < 24; i++) {
      const mid = (low + high) / 2;
      if (ok(mid)) low = mid; else high = mid;
    }
    return low;
  };
  // as strong as a screen can show it at this lightness
  const shownAt = (l, chroma, hue) => colourOf(l, last(chroma, (c) => colourOf(l, c, hue).every((v) => v >= -1e-4 && v <= 1.0001)), hue);
  const withLuminance = (want, chroma, hue) => shownAt(last(1, (l) => luminance(shownAt(l, chroma, hue)) <= want), chroma, hue);

  // each colour in a variable's value as [text, linear colour, alpha]
  const COLOUR = /#([0-9a-f]{6})\b|rgb\((\d+) (\d+) (\d+) \/ ([\d.]+)\)/gi;
  const read = (hex, r, g, b) => (hex ? [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16)) : [r, g, b].map(Number)).map((v) => linear(v / 255));
  // the lightest a switch may be: its white knob needs 3:1
  const KNOB = 0.3;
  const hex = (v) => Math.min(255, Math.max(0, v)).toString(16).padStart(2, '0');

  const recolour = () => {
    for (const name of painted) root.style.removeProperty(name);
    painted = [];
    if (!accent) return;
    const css = getComputedStyle(root);
    const colour = (name) => css.getPropertyValue(name).trim();
    const dark = css.colorScheme !== 'light';
    const own = read(accent.slice(1));
    const [chroma, hue] = chromaHue(own);
    const theirs = colour('--accent'), line = colour('--accent-line');
    const [strongest] = chromaHue(read(theirs.slice(1)));
    painted = colour('--accented').split(/\s+/);
    const values = painted.map((name) => colour(name).replace(COLOUR, (text, ...part) => {
      const was = read(...part);
      const [c] = chromaHue(was);
      // white, black and plain grey stay
      if (c < 0.004) return text;
      let want = luminance(was);
      // letters and lines a little lighter on dark: translucent grounds mix differently in another hue
      const top = name === '--accent' ? KNOB : 1;
      if (dark && ['--accent-ink', '--on-tag', '--accent', '--accent-line'].includes(name)) want = Math.max(want, Math.min(top, want * 1.08));
      // the accent itself comes as close to the chosen brightness as the contrast allows: lighter
      // on dark (up to KNOB under a switch's knob), darker on light. Not under a text (--flag).
      if ((text === theirs || text === line) && name !== '--flag') {
        want = dark ? Math.max(want, Math.min(luminance(own), top)) : Math.min(want, luminance(own));
      }
      const alpha = part[4] === undefined ? '' : hex(Math.round(255 * part[4]));
      return '#' + withLuminance(want, chroma * (c / strongest), hue).map((v) => hex(byte(Math.max(0, v)))).join('') + alpha;
    }));
    painted.forEach((name, i) => root.style.setProperty(name, values[i]));
  };

  const show = () => {
    const theme = choice !== 'system' ? choice : light.matches ? 'light' : 'black';
    const now = `${theme} ${accent}`;
    if (shown === now) return;
    shown = now;
    root.dataset.theme = theme;
    recolour();
    // what is painted by script (the frame editor) is painted anew
    document.dispatchEvent(new Event('appearance'));
  };

  show();
  light.addEventListener('change', show);
  window.__TAURI__.event.listen('appearance-changed', (e) => {
    choice = e.payload;
    sessionStorage.setItem('lectoscan.appearance', choice);
    show();
  });
  window.__TAURI__.event.listen('accent-changed', (e) => {
    accent = e.payload;
    sessionStorage.setItem('lectoscan.accent', accent);
    show();
  });
  // while a colour is being picked: shown in this window, stored only when it is chosen
  document.addEventListener('accent-preview', (e) => {
    accent = e.detail;
    show();
  });
}
