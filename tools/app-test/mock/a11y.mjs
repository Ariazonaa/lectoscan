// Using the window without a mouse and with a screen reader, headless in Chromium with a made-up
// app interface: on every page and in every dialog each control has a name, everything that
// reacts to a click can be reached with the keyboard, and text stands out from what is behind it.
// Nothing is read or saved.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node a11y.mjs /tmp/shots'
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

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
}

// The made-up interface (as in review.mjs): answers per command, a value or the body of a
// function of the arguments; every call recorded in window.__mock.calls.
function mockInterface(answers) {
  const calls = [];
  const handlers = {};
  window.__mock = {
    calls,
    emit: (name, payload) => (handlers[name] || []).forEach((f) => f({ payload })),
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, JSON.parse(JSON.stringify(args || {}))]);
        const a = answers[cmd];
        if (a && a.__fn) return new Function('args', a.__fn)(args || {});
        return a === undefined ? null : JSON.parse(JSON.stringify(a));
      },
    },
    event: {
      listen: async (name, f) => {
        (handlers[name] = handlers[name] || []).push(f);
        return () => { handlers[name] = (handlers[name] || []).filter((g) => g !== f); };
      },
    },
  };
}

// A made-up letter: date, sender, type and subject read from it.
const READ = { date: '2026-12-08', sender: 'Musterwerke GmbH', type: 'Rechnung', subject: 'Rechnung Nr. 17' };
const REVIEW = { __fn: `
  const read = ${JSON.stringify(READ)};
  const t = I18N.strings;
  const fields = ['date', 'sender', 'type', 'subject'].map((key) => ({
    key, label: t['review.field.' + key], value: read[key], read: read[key], edited: false,
  }));
  return { fields, name: [read.date, read.sender, read.subject].join(' '), edited: false, language: '' };` };

// three pages: a letter page (dark), a blank back, a page turned by its text
const PAGES = [
  { id: 1, sheet: 1, side: 'front', width: 1240, height: 1754, rotate: 0, blank: false },
  { id: 2, sheet: 1, side: 'back', width: 1240, height: 1754, rotate: 0, blank: true },
  { id: 3, sheet: 2, side: 'front', width: 1240, height: 1754, rotate: 180, blank: false },
];
const MARKS = (t) => [
  { id: 1, marks: [{ key: 'dark', text: t['mark.dark'] }] },
  { id: 3, marks: [{ key: 'turned', text: t['mark.turned'].replace('{deg}', '180') }] },
];

// A page as the app serves it: white paper with grey lines (made up).
const PAGE_SVG = `<svg xmlns="http://www.w3.org/2000/svg" width="1240" height="1754" viewBox="0 0 1240 1754">
  <rect width="1240" height="1754" fill="#fafafa"/>
  ${Array.from({ length: 24 }, (_, i) => `<rect x="160" y="${300 + i * 48}" width="${600 + (i * 97) % 300}" height="14" fill="#9ca3af"/>`).join('')}
</svg>`;

async function open(browser, page, lang, answers, size) {
  const t = texts(lang);
  // the pages come from http://page.localhost/ as on Windows
  const context = await browser.newContext({ viewport: size, deviceScaleFactor: 1, userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) Lectoscan-mock' });
  await context.route('http://page.localhost/**', (r) => r.fulfill({ contentType: 'image/svg+xml', body: PAGE_SVG }));
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(recordClicks);
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t },
    status: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false, device: null },
    ocr_languages: { system: 'windows', installed: [{ tag: 'de-DE', name: 'Deutsch' }, { tag: 'en-US', name: 'English' }], missing: [] },
    review_get: REVIEW,
    review_set: REVIEW,
    page_marks: { __fn: `const all = ${JSON.stringify(MARKS(t))}; return all.filter((m) => args.ids.includes(m.id));` },
    ...answers,
  });
  await p.goto(pathToFileURL(join(ui, page)).href);
  return { p, t, errors, context };
}


// Remembers which elements listen to clicks themselves.
function recordClicks() {
  const add = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function (type, ...rest) {
    if ((type === 'click' || type === 'dblclick') && this instanceof Element) this.setAttribute('data-clicks', '');
    return add.call(this, type, ...rest);
  };
}

// What is wrong with the page as it is shown now.
const faults = (p) => p.evaluate(() => {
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

// Tab goes through the page: every stop lies in what is shown (in a dialog: inside it).
async function tabs(p) {
  await p.evaluate(() => document.activeElement?.blur());
  const lost = new Set();
  let stops = 0;
  for (let i = 0; i < 60; i++) {
    await p.keyboard.press('Tab');
    const at = await p.evaluate(() => {
      const e = document.activeElement;
      if (!e || e === document.body) return null;
      const modal = [...document.querySelectorAll('[aria-modal="true"]')].filter((m) => m.checkVisibility()).pop();
      const cs = getComputedStyle(e);
      const box = e.getBoundingClientRect();
      const ring = cs.outlineStyle !== 'none' || cs.boxShadow !== 'none' || e.matches('input[type=checkbox], input[type=radio], input[type=range]');
      return { id: `${e.tagName.toLowerCase()}#${e.id}.${e.className}`, inside: !modal || modal.contains(e), size: box.width > 0, ring };
    });
    if (!at) break;
    stops++;
    if (!at.inside) lost.add(`Tab leaves the dialog: ${at.id}`);
    if (!at.size) lost.add(`Tab stops on nothing visible: ${at.id}`);
    if (!at.ring) lost.add(`no focus mark: ${at.id}`);
  }
  return { stops, lost: [...lost] };
}

// A dialog keeps the Tab key to itself, both ways round, and Escape closes it also when nothing in
// it has the focus (after a click on its text).
async function dialog(p, where, id) {
  const inside = () => p.evaluate((i) => document.getElementById(i).contains(document.activeElement), id);
  const last = () => p.evaluate((i) => {
    const all = [...document.getElementById(i).querySelectorAll('button, input, select')].filter((e) => !e.disabled && e.checkVisibility());
    all[all.length - 1].focus();
  }, id);
  await last();
  await p.keyboard.press('Tab');
  check(await inside(), `${where}: Tab after the last button stays inside`);
  await p.keyboard.press('Shift+Tab');
  check(await inside(), `${where}: Shift+Tab stays inside`);
  await p.evaluate(() => document.activeElement.blur());
  await p.keyboard.press('Tab');
  check(await inside(), `${where}: Tab comes back in`);
  await p.evaluate(() => document.activeElement.blur());
  const pages = await p.evaluate(() => ui.pages.length);
  await p.keyboard.press('Delete');
  check(await p.evaluate(() => ui.pages.length) === pages, `${where}: Delete takes no page away behind it`);
  await p.keyboard.press('Escape');
  check(await p.locator(`#${id}`).isHidden(), `${where}: Escape closes it`);
}

async function look(p, where) {
  await p.waitForTimeout(250);
  if (shots) await p.screenshot({ path: join(shots, `${where.replace(/\W+/g, '-')}.png`) });
  const bad = await faults(p);
  const t = await tabs(p);
  const wrong = [...bad, ...t.lost];
  check(wrong.length === 0, `${where}: ${t.stops} stops${wrong.map((w) => `\n       ${w}`).join('')}`);
}

async function windows(browser, lang, theme) {
  const s = JSON.parse(JSON.stringify(settings));
  Object.assign(s, { language: lang, appearance: theme });
  const { p, errors, context } = await open(browser, 'index.html', lang, {
    settings_get: s,
    is_set_up: true,
    scanner_ip: '',
    scanner_folders: { supported: true, folders: [], error: null },
    recent_list: [],
    suggested_name: '2026-12-08 Musterwerke GmbH Rechnung Nr. 17',
    update_known: { version: null, notes: null, updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false },
    part_sizes: [],
    target_choices: [],
  }, { width: 1280, height: 840 });
  const at = `${lang} ${theme}`;
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
  await look(p, `${at} main, empty`);
  await p.evaluate((pages) => window.__mock.emit('pages-added', { pages, error: null, profile: 'pdocs' }), PAGES);
  await p.waitForSelector('#preview:not([hidden])');
  await p.locator('#strip .thumb').nth(0).click();
  await look(p, `${at} main, pages`);
  await p.locator('#viewPage').click();
  await look(p, `${at} viewer`);
  await p.keyboard.press('Escape');
  check(await p.locator('#viewer').isHidden(), `${at} viewer: Escape closes it`);
  // a dialog over the pages
  await p.evaluate(() => openEditor(ui.settings.profiles[0]));
  await dialog(p, `${at} profile over the pages`, 'profEdit');
  await p.locator('#toRecent').click();
  await look(p, `${at} recent`);
  await p.locator('#toSettings').click();
  for (const tab of ['general', 'scanner', 'documents', 'automation']) {
    await p.locator(`#tab-${tab}`).click();
    await look(p, `${at} settings ${tab}`);
  }
  await p.evaluate(() => openEditor(ui.settings.profiles[0]));
  await look(p, `${at} profile`);
  await dialog(p, `${at} profile`, 'profEdit');
  await p.evaluate(() => openScanFolder(null));
  await look(p, `${at} scanner folder`);
  await dialog(p, `${at} scanner folder`, 'sfEdit');
  check(errors.length === 0, `${at}: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch();
await Promise.all(['light', 'black', 'grey', 'warm', 'contrast', 'glass'].map((theme, i) => windows(browser, i % 2 ? 'de' : 'en', theme)));
await browser.close();
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
