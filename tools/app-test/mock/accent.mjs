// The accent colour chosen in the settings (ui/appearance.js), headless in Chromium: every theme
// with every colour offered and some hard ones (pure yellow, navy, white, black) keeps the contrast
// it has with its own accent; the switches in the settings; both windows follow at once.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node accent.mjs /tmp/shots'
// Screenshots go to the folder given (none without one). Exit code 1 when a check fails.

import { readFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '../../..');
const ui = join(repo, 'apps/lectoscan/ui');
const shots = process.argv[2] || '';
if (shots) mkdirSync(shots, { recursive: true });
const settings = JSON.parse(readFileSync(join(here, 'settings.json'), 'utf8'));
const texts = (lang) => JSON.parse(readFileSync(join(repo, `crates/lectoscan-app/locales/${lang}.json`), 'utf8'));
const THEMES = ['black', ...[...readFileSync(join(ui, 'app.css'), 'utf8').matchAll(/^:root\[data-theme="(\w+)"\]/gm)].map((m) => m[1])];
// as offered by the app (settings.rs)
const OFFERED = [...readFileSync(join(repo, 'crates/lectoscan-app/src/settings.rs'), 'utf8')
  .matchAll(/view\("(#\w{6})", i18n::t\("(settings\.accent\.\w+)"\)\)/g)].map((m) => [m[1], m[2]]);
const HARD = ['#ffff00', '#000080', '#ffffff', '#000000', '#00ff00', '#ff0000', '#0000ff'];

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
}

function mockInterface(answers) {
  const calls = [], handlers = {};
  window.__mock = { calls, emit: (name, payload) => (handlers[name] || []).forEach((f) => f({ payload })) };
  let stored = answers.settings_get;
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, JSON.parse(JSON.stringify(args || {}))]);
        if (cmd === 'settings_get') return JSON.parse(JSON.stringify(stored));
        if (cmd === 'settings_set') {
          stored = args.settings;
          window.__mock.emit('accent-changed', stored.accent);
        }
        return answers[cmd] === undefined ? null : JSON.parse(JSON.stringify(answers[cmd]));
      },
    },
    event: { listen: async (name, f) => { (handlers[name] = handlers[name] || []).push(f); return () => {}; } },
  };
}

async function open(browser, file, lang, theme, accent) {
  const t = texts(lang);
  const context = await browser.newContext({ viewport: { width: 1280, height: 840 }, deviceScaleFactor: 1, reducedMotion: 'reduce' });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(`window.LECTOSCAN_APPEARANCE = '${theme}'; window.LECTOSCAN_ACCENT = '${accent}';`);
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t, platform: 'windows' },
    status: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false,
      device: { model: 'ScanSnap iX1600', firmware: '0T00', pages_total: 148212, roller_sheets: 200000, roller_due: false } },
    settings_get: { ...settings, language: lang, appearance: theme, accent },
    has_identity: true, suggested_name: '2026-12-23 Dokument', update_known: { version: '9.9.9', notes: '', updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false }, part_sizes: [], target_choices: [], recent_list: [], page_marks: [],
    appearances: [...THEMES, 'system'].map((id) => ({ id, name: t[`settings.appearance.${id}`] })),
    accents: OFFERED.map(([colour, key]) => ({ colour, name: t[key] })),
  });
  await p.goto(pathToFileURL(join(ui, file)).href);
  return { p, t, errors, context };
}

// Every variable of the theme as the page sees it.
const variables = (p) => p.evaluate(() => {
  const css = getComputedStyle(document.documentElement);
  return Object.fromEntries(['bg', 'backdrop', 'panel', 'group', 'dialog', 'raised', 'tint', 'nav', 'primary', 'on-primary', 'tag', 'on-tag', 'flag', 'on-flag',
    'accent', 'accent-line', 'accent-ink', 'text', 'strong', 'muted', 'dim', 'knob', 'solid', 'viewer', 'well', 'focus', 'on']
    .map((n) => [n, css.getPropertyValue(`--${n}`).trim()]));
});

const colours = (v) => [...v.matchAll(/#([0-9a-f]{6})([0-9a-f]{2})?\b|rgb\((\d+) (\d+) (\d+) \/ ([\d.]+)\)/gi)].map((m) => (m[1]
  ? [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16)).concat(m[2] ? parseInt(m[2], 16) / 255 : 1)
  : [m[3], m[4], m[5], m[6]].map(Number)));
const over = (t, b) => [0, 1, 2].map((i) => t[i] * t[3] + b[i] * (1 - t[3])).concat(1);
const lum = (c) => {
  const [r, g, b] = c.map((v) => v / 255).map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a, b) => (Math.max(lum(a), lum(b)) + 0.05) / (Math.min(lum(a), lum(b)) + 0.05);
// the layers painted one on the other, a gradient with each of its colours (as tests/ui_colours.rs)
function grounds(v, layers) {
  let below = [[0, 0, 0, 1]];
  for (const layer of layers.split(' ')) {
    if (layer === 'backdrop') { below = below.concat(colours(v[layer]).flatMap((t) => below.map((b) => over(t, b)))); continue; }
    const cut = v[layer].includes('gradient(') ? v[layer].lastIndexOf('), ') : -1;
    for (const part of cut < 0 ? [v[layer]] : [v[layer].slice(cut + 2), v[layer].slice(0, cut + 1)]) below = colours(part).flatMap((t) => below.map((b) => over(t, b)));
  }
  return below;
}
const least = (v, [text, on]) => Math.min(...grounds(v, on).map((g) => contrast(over(colours(v[text])[0], g), g)));
const TEXT = [
  ['accent-ink', 'bg backdrop'], ['accent-ink', 'bg backdrop panel'], ['accent-ink', 'bg backdrop panel group'], ['on-tag', 'bg backdrop panel group tag'],
  ['strong', 'bg backdrop panel nav'], ['text', 'tint'], ['muted', 'tint'], ['on-primary', 'bg primary'], ['on-flag', 'flag'], ['text', 'bg backdrop panel'],
  ['dim', 'bg backdrop panel'], ['muted', 'raised'], ['dim', 'viewer'], ['text', 'solid'], ['text', 'bg backdrop panel well'], ['strong', 'bg backdrop panel on'],
];
const LINES = [['accent-line', 'bg backdrop panel'], ['accent', 'bg backdrop panel'], ['knob', 'accent'], ['focus', 'bg backdrop panel']];

async function keepsContrast(browser, theme) {
  const { p, errors, context } = await open(browser, 'index.html', 'en', theme, '');
  const own = await variables(p);
  let worst = [99, ''];
  const low = [];
  for (const accent of [...OFFERED.map(([c]) => c), ...HARD]) {
    await p.evaluate((a) => window.__mock.emit('accent-changed', a), accent);
    const v = await variables(p);
    for (const [pairs, want] of [[TEXT, theme === 'contrast' ? 7 : 4.5], [LINES, 3]]) {
      for (const pair of pairs) {
        const [is, was] = [least(v, pair), least(own, pair)];
        // what the theme itself does not reach is not asked of the colour, but it gets no worse
        const need = Math.min(want, was) * (pairs === LINES ? 0.96 : 0.993);
        if (is - need < worst[0]) worst = [is - need, `${accent} ${pair.join(' on ')} ${is.toFixed(2)}, own ${was.toFixed(2)}`];
        if (is < need) low.push(`${accent} ${pair.join(' on ')} ${is.toFixed(2)} (own ${was.toFixed(2)})`);
      }
    }
  }
  check(low.length === 0, `${theme}: contrast kept, tightest ${worst[1]} ${low.slice(0, 6).join('; ')}`);
  await p.evaluate(() => window.__mock.emit('accent-changed', ''));
  check(JSON.stringify(await variables(p)) === JSON.stringify(own), `${theme}: back to its own`);
  check(errors.length === 0, `${theme}: no script errors ${errors.join('; ')}`);
  await context.close();
}

async function choosing(browser, lang) {
  const { p, t, errors, context } = await open(browser, 'index.html', lang, 'black', '');
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.evaluate(() => openSettings());
  const sent = () => p.evaluate(() => window.__mock.calls.filter(([c]) => c === 'settings_set').pop()[1].settings.accent);
  const accent = async () => (await variables(p)).accent;
  const on = () => p.evaluate(() => [...document.querySelectorAll('.swatches .on')].map((b) => b.id || b.title).join());
  check((await on()) === 'accentNone', `${lang}: the theme's own at first`);
  check((await p.locator('#accents button').count()) === OFFERED.length, `${lang}: ${OFFERED.length} colours`);
  await p.locator('#accents button').nth(4).click();
  await p.waitForFunction(() => document.querySelector('#accents .on'));
  check((await sent()) === OFFERED[4][0] && (await on()) === t[OFFERED[4][1]] && (await accent()) !== '#2f6bff', `${lang}: ${await on()} chosen, ${await accent()}`);
  if (shots) await p.screenshot({ path: join(shots, `accent-settings-${lang}.png`) });
  // the window follows while the colour is being picked, nothing is stored yet
  const pick = (c, ...events) => p.locator('#accentOwn').evaluate((e, [v, names]) => { e.value = v; names.forEach((n) => e.dispatchEvent(new Event(n))); }, [c, events]);
  const saved = await p.evaluate(() => window.__mock.calls.filter(([c]) => c === 'settings_set').length);
  const seen = [];
  for (const c of ['#00c853', '#7a00ff']) {
    await pick(c, 'input');
    await p.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    seen.push(await accent());
  }
  check(new Set([...seen, '#f36d06']).size === 3 && (await on()) === 'accentOwn', `${lang}: follows live ${seen}`);
  check((await p.evaluate(() => window.__mock.calls.filter(([c]) => c === 'settings_set').length)) === saved, `${lang}: not stored while picking`);
  // left with Escape: the browser puts the first colour back, the window the one stored
  await p.locator('#accentOwn').evaluate((e) => { e.addEventListener('click', (x) => x.preventDefault(), { once: true }); e.value = '#2f6bff'; e.click(); });
  await pick('#7a00ff', 'input');
  await pick('#2f6bff', 'input');
  await p.evaluate(() => window.dispatchEvent(new Event('focus')));
  await p.waitForTimeout(300);
  check((await accent()) === '#f36d06' && (await on()) === t[OFFERED[4][1]], `${lang}: Escape brings the stored one back`);
  const ms = await p.evaluate(() => { const t = performance.now(); for (let i = 0; i < 50; i++) document.dispatchEvent(new CustomEvent('accent-preview', { detail: `#7a3c${(16 + i).toString(16)}` })); return (performance.now() - t) / 50; });
  check(ms < 16, `${lang}: quick enough for every frame (${ms.toFixed(1)} ms)`);
  await pick('#7a3cff', 'input', 'change');
  await p.waitForFunction(() => document.querySelector('#accentOwn.on'));
  check((await sent()) === '#7a3cff' && (await on()) === 'accentOwn', `${lang}: one's own chosen`);
  const now = await accent();
  await p.reload();
  check((await accent()) === now, `${lang}: kept after a reload (language)`);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.evaluate(() => openSettings());
  await p.locator('#accentNone').click();
  await p.waitForFunction(() => document.querySelector('#accentNone.on'));
  check((await sent()) === '' && (await accent()) === '#2f6bff', `${lang}: back to the theme's`);
  check(errors.length === 0, `${lang}: no script errors ${errors.join('; ')}`);
  await context.close();
  const q = await open(browser, 'quick.html', lang, 'light', '#ec4899');
  check((await variables(q.p)).accent !== '#2f6bff' && q.errors.length === 0, `${lang}: the small window has it at once`);
  await q.context.close();
}

async function pictures(browser, theme, [colour, key]) {
  const { p, context } = await open(browser, 'index.html', 'de', theme, colour);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.waitForTimeout(150);
  await p.screenshot({ path: join(shots, `accent-${theme}-${key.split('.').pop()}.png`) });
  await context.close();
}

const browser = await chromium.launch();
check(OFFERED.length === 7, `the colours offered are read: ${OFFERED.length}`);
await Promise.all([...THEMES.map((t) => keepsContrast(browser, t)), choosing(browser, 'de'), choosing(browser, 'en')]);
if (shots) await Promise.all(['black', 'glass', 'light'].flatMap((t) => [1, 3, 6].map((i) => pictures(browser, t, OFFERED[i]))));
await browser.close();
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
