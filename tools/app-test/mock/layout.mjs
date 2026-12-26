// The windows' layout at their default size, headless in Chromium with a made-up app interface:
// the main window's page tools stay on one line in every language (buttons that are not
// shown take no room), and the small window grows with the fields read and the page hints, so
// its Save button is never cut off (on a low screen the content scrolls, the buttons stay).
// Nothing is read or saved, only the calls are recorded.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node layout.mjs /tmp/shots'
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

const calls = (p, cmd) => p.evaluate((c) => window.__mock.calls.filter(([n]) => n === c).map(([, a]) => a), cmd);

// The page tools as laid out: the buttons shown with their rows, and those hidden without room.
const tools = (p) => p.evaluate(() => {
  const all = [...document.querySelectorAll('#preview .tools > *')];
  const shown = all.filter((e) => getComputedStyle(e).display !== 'none');
  const hidden = all.filter((e) => getComputedStyle(e).display === 'none');
  return {
    shown: shown.map((e) => e.id),
    rows: new Set(shown.map((e) => Math.round(e.getBoundingClientRect().top))).size,
    // nothing invisible keeps its room
    ghosts: shown.filter((e) => getComputedStyle(e).visibility === 'hidden' || getComputedStyle(e).opacity === '0').map((e) => e.id),
    hiddenRoom: hidden.filter((e) => e.getBoundingClientRect().width > 0).map((e) => e.id),
    frame: Math.round(document.getElementById('frame').getBoundingClientRect().height),
    width: Math.round(document.querySelector('#preview .tools').getBoundingClientRect().width),
  };
});

async function main(browser, lang) {
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  const { p, errors, context } = await open(browser, 'index.html', lang, {
    settings_get: s,
    is_set_up: true,
    suggested_name: '2026-12-08 Musterwerke GmbH Rechnung Nr. 17',
    update_known: { version: null, notes: null, updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false },
    part_sizes: [],
    target_choices: [],
  }, { width: 1280, height: 840 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.evaluate((pages) => window.__mock.emit('pages-added', { pages, error: null, profile: 'pdocs' }), PAGES);
  await p.waitForSelector('#preview:not([hidden])');
  await p.locator('#strip .thumb').nth(0).click();
  const plain = await tools(p);
  check(plain.rows === 1, `${lang} main: the page tools on one line ${JSON.stringify(plain)}`);
  check(!plain.shown.includes('keepBlank') && !plain.shown.includes('undo') && plain.hiddenRoom.length === 0,
    `${lang} main: "keep" and "undo" take no room while not shown`);
  // the blank back chosen: "Keep it after all"; a page turned: "Undo"
  await p.locator('#strip .thumb').nth(1).click();
  await p.locator('#rotate').click();
  const both = await tools(p);
  check(both.shown.includes('keepBlank') && both.shown.includes('undo'), `${lang} main: "keep" and "undo" shown ${JSON.stringify(both.shown)}`);
  check(both.rows === 1, `${lang} main: still one line with them ${JSON.stringify(both)}`);
  check(both.ghosts.length === 0, `${lang} main: no invisible button keeps its room`);
  check(both.frame === plain.frame, `${lang} main: the page keeps its size (${plain.frame} / ${both.frame} px)`);
  if (shots) await p.screenshot({ path: join(shots, `main-tools-${lang}.png`) });
  // two pages chosen for joining (Ctrl+click): the two join buttons come in addition
  await p.locator('#strip .thumb').nth(0).click();
  await p.locator('#strip .thumb').nth(2).click({ modifiers: ['Control'] });
  const joined = await tools(p);
  check(joined.shown.includes('joinSide') && joined.shown.includes('joinStack'), `${lang} main: the join buttons for two pages`);
  console.log(`info ${lang} main: with the join buttons ${joined.rows} line(s), page ${joined.frame} px`);
  if (shots) await p.screenshot({ path: join(shots, `main-join-${lang}.png`) });
  check(errors.length === 0, `${lang} main: no script errors ${errors.join('; ')}`);
  await context.close();
}

// The sidebar leads to every page and back, and the settings' tabs together show every card once.
async function navigation(browser, lang) {
  const { p, errors, context } = await open(browser, 'index.html', lang, {
    settings_get: { ...settings, language: lang },
    is_set_up: true,
    scanner_ip: '',
    scanner_folders: { supported: true, folders: [], error: null },
    sane_view: { supported: true, chosen: null, paper: 'a4' },
    recent_list: [],
    suggested_name: 'x',
    update_known: { version: null, notes: null, updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false },
    part_sizes: [],
    target_choices: [],
  }, { width: 900, height: 640 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  for (const [button, view] of [['toRecent', 'viewRecent'], ['toSettings', 'viewSettings'], ['toMain', 'viewMain'], ['toSettings', 'viewSettings']]) {
    await p.locator(`#${button}`).click();
    const at = await p.evaluate(() => ({
      views: [...document.querySelectorAll('.view')].filter((v) => !v.hidden).map((v) => v.id),
      current: [...document.querySelectorAll('.navitem[aria-current]')].map((b) => b.id),
    }));
    check(at.views.join() === view && at.current.join() === button, `${lang} sidebar: ${button} ${JSON.stringify(at)}`);
  }
  const seen = [];
  for (const tab of await p.locator('#tabs button').all()) {
    await tab.click();
    const at = await p.evaluate(() => {
      const body = document.querySelector('#viewSettings .pagebody');
      return { cards: [...document.querySelectorAll('#settingsGrid > .card')].map((c, i) => (c.hidden ? -1 : i)).filter((i) => i >= 0),
        wide: body.scrollWidth > body.clientWidth };
    });
    check(at.cards.length > 0 && !at.wide, `${lang} settings: a tab with cards that fit the smallest window ${JSON.stringify(at)}`);
    seen.push(...at.cards);
  }
  const all = await p.locator('#settingsGrid > .card').count();
  check(seen.length === all && new Set(seen).size === all, `${lang} settings: every card in exactly one tab (${seen.length} / ${all})`);
  check(errors.length === 0, `${lang} sidebar: no script errors ${errors.join('; ')}`);
  await context.close();
}

// The small window as the app sizes it: the height the page asks for (quick_fit), at most `screen`.
async function sized(p, screen) {
  await p.waitForTimeout(150);
  const asked = (await calls(p, 'quick_fit')).map((a) => a.height);
  const want = Math.max(540, asked.length ? asked[asked.length - 1] : 0);
  await p.setViewportSize({ width: 460, height: Math.min(want, screen) });
  await p.waitForTimeout(100);
  return p.evaluate(() => {
    const save = document.getElementById('save').getBoundingClientRect();
    const scroll = document.getElementById('openScroll');
    return {
      height: innerHeight,
      save: { top: Math.round(save.top), bottom: Math.round(save.bottom) },
      drop: Math.round(document.getElementById('drop').getBoundingClientRect().bottom),
      scrolls: scroll.scrollHeight > scroll.clientHeight + 1,
      page: document.scrollingElement.scrollHeight > innerHeight + 1,
    };
  }).then((v) => ({ ...v, want }));
}

async function quick(browser, lang) {
  const t = texts(lang);
  const q = {
    result: { pages: PAGES, error: null, profile: 'pdocs' },
    name: '2026-12-08 Musterwerke GmbH Rechnung Nr. 17', targets: 'Dokumente', profile: 'Dokumente', format: 'pdf',
    ocr: true, drop_blank: true, ask: false, offer: [], parts: [1], note: null, automatic: false, docs: [], profiles: [],
    choices: [], saved: null, collecting: false, direct: false, timeout_secs: 0,
  };
  const { p, errors, context } = await open(browser, 'quick.html', lang, {
    quick_get: q,
    quick_save: { __fn: 'return { saved: { path: "/home/test/Scans/x.pdf", paths: [], copies: [], documents: 1, files: [], pages: 2 }, note: null };' },
  }, { width: 460, height: 540 });
  await p.waitForSelector('#fieldsWrap:not([hidden])');
  await p.waitForSelector('#marks:not([hidden])');
  // the fields unfolded: four inputs and the read-again row
  await p.locator('#fieldsWrap summary').click();
  await p.waitForSelector('#fieldsBox:not([hidden]) input[data-key="sender"]');
  const open1 = await sized(p, 1040);
  check(open1.want > 540, `${lang} quick: asks for more room with the fields open (${open1.want} px)`);
  check(open1.save.bottom <= open1.height && open1.drop <= open1.height, `${lang} quick: Save fully in sight ${JSON.stringify(open1)}`);
  check(!open1.scrolls && !open1.page, `${lang} quick: nothing to scroll when the screen is tall enough`);
  if (shots) await p.screenshot({ path: join(shots, `quick-fields-${lang}.png`) });
  // a low screen: as tall as it is, the content scrolls, the buttons stay at the bottom
  const low = await sized(p, 600);
  check(low.height === 600 && low.save.bottom <= 600 && low.drop <= 600, `${lang} quick: on a low screen Save stays in sight ${JSON.stringify(low)}`);
  check(low.scrolls && !low.page, `${lang} quick: only the content scrolls`);
  await p.locator('#openScroll').evaluate((e) => { e.scrollTop = e.scrollHeight; });
  const end = await p.evaluate(() => Math.round(document.getElementById('save').getBoundingClientRect().bottom));
  check(end === low.save.bottom, `${lang} quick: the buttons do not move while scrolling`);
  if (shots) await p.screenshot({ path: join(shots, `quick-low-${lang}.png`) });
  // folded again: asks for less
  await p.locator('#openScroll').evaluate((e) => { e.scrollTop = 0; });
  await p.locator('#fieldsWrap summary').click();
  const folded = await sized(p, 1040);
  check(folded.want < open1.want && folded.save.bottom <= folded.height, `${lang} quick: smaller again when folded (${folded.want} px)`);
  // saved: the window's own height is enough
  await p.locator('#save').click();
  await p.waitForSelector('#done:not([hidden])');
  await p.waitForTimeout(150);
  const last = (await calls(p, 'quick_fit')).pop();
  check(last && last.height === 0, `${lang} quick: after saving no extra room ${JSON.stringify(last)}`);
  check(errors.length === 0, `${lang} quick: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch();
try {
  for (const lang of ['de', 'en', 'fr', 'es', 'it']) {
    await main(browser, lang);
    await quick(browser, lang);
    await navigation(browser, lang);
  }
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
