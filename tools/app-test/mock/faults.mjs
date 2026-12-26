// What is wrong on a page for someone without a mouse or with a screen reader (see a11y.mjs and
// ../web.mjs).

// Remembers which elements listen to clicks themselves.
export function recordClicks() {
  const add = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function (type, ...rest) {
    if ((type === 'click' || type === 'dblclick') && this instanceof Element) this.setAttribute('data-clicks', '');
    return add.call(this, type, ...rest);
  };
}

// What is wrong with the page as it is shown now.
export const faults = (p) => p.evaluate(() => {
  const found = [];
  const shown = (e) => e.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) && e.getBoundingClientRect().width > 0;
  const modal = [...document.querySelectorAll('[aria-modal="true"]')].filter(shown).pop();
  const all = [...(modal || document.body).querySelectorAll('*')].filter(shown);
  const say = (e) => `${e.tagName.toLowerCase()}${e.id ? '#' + e.id : ''}${e.className && e.className.baseVal === undefined ? '.' + String(e.className).trim().replace(/\s+/g, '.') : ''} "${(e.textContent || '').trim().slice(0, 30)}"`;
  const byIds = (ids) => (ids || '').split(/\s+/).map((i) => document.getElementById(i)?.textContent || '').join(' ').trim();
  const control = 'button, a[href], input, select, textarea, [tabindex]:not([tabindex="-1"]), [role="button"], [role="switch"], [role="checkbox"]';
  for (const e of all.filter((x) => x.matches(control))) {
    if (e.type === 'hidden') continue;
    const label = [...(e.labels || [])].map((l) => l.textContent).join(' ');
    const own = e.matches('input, select, textarea') ? '' : e.textContent;
    const name = byIds(e.getAttribute('aria-labelledby')) || e.getAttribute('aria-label') || label || own || e.title || '';
    if (!/[\p{L}\p{N}]/u.test(name)) found.push(`no name: ${say(e)}`);
  }
  // a click works on something the keyboard cannot reach (and that holds nothing it can)
  for (const e of all.filter((x) => x.hasAttribute('data-clicks') || x.onclick)) {
    if (e.tabIndex >= 0 || e.matches('label, form, [aria-modal]') || e.querySelector(control) || e.closest('button, a[href], label')) continue;
    if (e.getAttribute('role') === 'tab') continue;
    // the large page: its double click zooms, as the keys 0 and 1 do
    if (e.id === 'vStage') continue;
    found.push(`mouse only: ${say(e)}`);
  }
  // contrast, where the colours behind the text are plain
  const parse = (c) => { const m = c.match(/[\d.]+/g).map(Number); return { r: m[0], g: m[1], b: m[2], a: m[3] ?? 1 }; };
  const over = (f, b) => ({ r: f.r * f.a + b.r * (1 - f.a), g: f.g * f.a + b.g * (1 - f.a), b: f.b * f.a + b.b * (1 - f.a), a: 1 });
  const lum = (c) => { const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b); };
  for (const e of all) {
    if (![...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim())) continue;
    if (e.closest(':disabled, [aria-disabled="true"], .off')) continue;
    const layers = [];
    let plain = true;
    let opacity = 1;
    for (let x = e; x; x = x.parentElement) {
      const cs = getComputedStyle(x);
      opacity *= Number(cs.opacity);
      if (cs.backgroundImage !== 'none') { plain = false; break; }
      if (!/^rgba?\(/.test(cs.backgroundColor)) { plain = false; break; }
      const b = parse(cs.backgroundColor);
      if (b.a > 0) layers.push(b);
      if (b.a === 1) break;
    }
    const cs = getComputedStyle(e);
    if (!plain || !layers.length || layers[layers.length - 1].a !== 1 || !/^rgba?\(/.test(cs.color)) continue;
    let back = layers.pop();
    while (layers.length) back = over(layers.pop(), back);
    const ink = parse(cs.color);
    const text = over({ ...ink, a: ink.a * opacity }, back);
    const [hi, lo] = [lum(text), lum(back)].sort((a, b) => b - a);
    const ratio = (hi + 0.05) / (lo + 0.05);
    const size = parseFloat(cs.fontSize);
    const large = size >= 24 || (size >= 18.6 && Number(cs.fontWeight) >= 700);
    if (ratio < (large ? 3 : 4.5)) found.push(`contrast ${ratio.toFixed(1)}: ${say(e)}`);
  }
  return [...new Set(found)];
});
