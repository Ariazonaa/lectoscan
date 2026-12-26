// Checking a scan before saving (ui/fields.js and the strip's hints), headless in Chromium with
// a made-up app interface: the fields read from the document, correcting one, "Reset", "Read
// again" in another language, the hints on the thumbnails and "Check marked pages", in the main
// and the small window. Nothing is read or saved, only the calls are recorded.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node review.mjs /tmp/shots'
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

// The made-up interface (as in after-save.mjs): answers per command, a value or the body of a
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

// The document's fields as read, and a made-up review: the name is date, sender and subject.
const READ = { date: '2026-12-08', sender: 'Musterwerke GmbH', type: 'Rechnung', subject: 'Rechnung Nr. 17' };
const REVIEW = `
  const read = ${JSON.stringify(READ)};
  const t = I18N.strings;
  window.__rv = window.__rv || { values: { ...read }, lang: '' };
  const rv = window.__rv;
  if (args.values) {
    if (args.values.date && !/^\\d{4}-\\d\\d-\\d\\d$/.test(args.values.date)) throw t['review.bad_date'].replace('{value}', args.values.date);
    Object.assign(rv.values, args.values);
  }
  if (args.reset) rv.values = { ...read };
  if (args.again) { rv.values = { ...read }; rv.lang = args.language || ''; }
  const fields = ['date', 'sender', 'type', 'subject'].map((key) => ({
    key, label: t['review.field.' + key], value: rv.values[key], read: read[key], edited: rv.values[key] !== read[key],
  }));
  return { fields, name: [rv.values.date, rv.values.sender, rv.values.subject].join(' '),
    edited: fields.some((f) => f.edited), language: rv.lang };
`;
const review = (extra) => ({ __fn: extra + `
  const answer = () => { ${REVIEW} };
  if (args.again && window.__holdAgain) {
    window.__holdAgain = false;
    window.__mock.emit('review-progress', { done: 1, total: 2 });
    return new Promise((done) => { window.__readAgain = () => done(answer()); });
  }
  return answer();` });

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

async function open(browser, page, lang, answers, size) {
  const t = texts(lang);
  const context = await browser.newContext({ viewport: size, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t },
    status: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false, device: null },
    ocr_languages: { system: 'windows', installed: [{ tag: 'de-DE', name: 'Deutsch' }, { tag: 'en-US', name: 'English' }], missing: [] },
    review_get: review(''),
    review_set: review(''),
    // the name while typing: nothing stored, a date not whole yet stays as it was
    review_preview: { __fn: `
      const rv = window.__rv || { values: ${JSON.stringify(READ)} };
      const v = { ...rv.values, ...args.values };
      if (!/^\\d{4}-\\d\\d-\\d\\d$/.test(v.date)) v.date = rv.values.date;
      return [v.date, v.sender, v.subject].join(' ');` },
    review_reset: review('args.reset = true;'),
    review_read_again: review('args.again = true;'),
    page_marks: { __fn: `const all = ${JSON.stringify(MARKS(t))}; return all.filter((m) => args.ids.includes(m.id));` },
    ...answers,
  });
  await p.goto(pathToFileURL(join(ui, page)).href);
  return { p, t, errors, context };
}

const calls = (p, cmd) => p.evaluate((c) => window.__mock.calls.filter(([n]) => n === c).map(([, a]) => a), cmd);
const visible = (p, sel) => p.locator(sel).isVisible();
const waitCall = (p, cmd, n = 1) => p.waitForFunction(([c, k]) => window.__mock.calls.filter(([x]) => x === c).length >= k, [cmd, n]);

async function main(browser, lang) {
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  s.name_pattern = '{dokdatum} {absender} {betreff}';
  s.profiles[0].name_pattern = s.name_pattern;
  const { p, t, errors, context } = await open(browser, 'index.html', lang, {
    settings_get: s,
    is_set_up: true,
    suggested_name: '2026-12-08 Musterwerke GmbH Rechnung Nr. 17',
    update_known: { version: null, notes: null, updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false },
    part_sizes: [],
    target_choices: [],
    save_pdf: { __fn: 'return { saved: { path: "/home/test/Scans/x.pdf", paths: ["/home/test/Scans/x.pdf"], copies: [], documents: 1, files: [], pages: 2 }, done: [1, 3], error: null };' },
  }, { width: 1280, height: 840 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings && review);
  await p.evaluate((pages) => window.__mock.emit('pages-added', { pages, error: null, profile: 'pdocs' }), PAGES);
  await p.waitForSelector('#reviewBox:not([hidden]) input[data-key="sender"]');

  // the fields the pattern and the metadata use, as read
  const labels = await p.locator('#reviewBox .rfield > span').allTextContents();
  check(JSON.stringify(labels) === JSON.stringify(['date', 'sender', 'type', 'subject'].map((k) => t[`review.field.${k}`])),
    `${lang} main: the four fields ${JSON.stringify(labels)}`);
  check((await p.locator('#reviewBox input[data-key="sender"]').inputValue()) === READ.sender, `${lang} main: the sender as read`);
  const asked = (await calls(p, 'review_get')).pop();
  check(JSON.stringify(asked.pages) === '[1,3]' && asked.quick === false, `${lang} main: asked for the pages kept (the blank back left out)`);
  check(!(await p.locator('#reviewBox .rreset').isVisible()) || (await p.locator('#reviewBox .rreset').evaluate((e) => e.style.visibility)) === 'hidden',
    `${lang} main: no Reset before a correction`);

  // corrected by keyboard: Tab into the field, type, Enter
  await p.locator('#reviewBox input[data-key="date"]').focus();
  await p.keyboard.press('Tab');
  check(await p.locator('#reviewBox input[data-key="sender"]').evaluate((e) => e === document.activeElement), `${lang} main: Tab reaches the next field`);
  await p.keyboard.press('Control+A');
  await p.keyboard.type('Beispiel AG');
  await p.keyboard.press('Enter');
  await waitCall(p, 'review_set');
  const set = (await calls(p, 'review_set'))[0];
  check(set.values.sender === 'Beispiel AG' && set.values.date === READ.date && JSON.stringify(set.pages) === '[1,3]',
    `${lang} main: the values go to the app`);
  await p.waitForFunction(() => document.getElementById('name').value.includes('Beispiel AG'));
  check((await p.locator('#name').inputValue()) === '2026-12-08 Beispiel AG Rechnung Nr. 17', `${lang} main: the name follows`);
  check(await p.locator('#reviewBox input[data-key="sender"]').evaluate((e) => e.closest('label').classList.contains('edited')),
    `${lang} main: the field is marked as corrected`);
  check((await p.locator('#reviewBox input[data-key="sender"]').getAttribute('title')) === t['review.read_as'].replace('{value}', READ.sender),
    `${lang} main: the tooltip says what was read`);
  // while typing: the name follows after a short pause, nothing is taken yet, no message
  const setsBefore = (await calls(p, 'review_set')).length;
  await p.locator('#reviewBox input[data-key="subject"]').focus();
  await p.keyboard.press('Control+A');
  await p.keyboard.type('Mahn');
  await p.waitForFunction(() => document.getElementById('name').value.endsWith(' Mahn'), null, { timeout: 3000 }).catch(() => {});
  check((await p.locator('#name').inputValue()) === '2026-12-08 Beispiel AG Mahn', `${lang} main: the name follows while typing`);
  check((await calls(p, 'review_set')).length === setsBefore, `${lang} main: typing alone takes nothing`);
  check((await calls(p, 'review_preview')).length <= 2, `${lang} main: asked after a pause, not per key`);
  // Escape while still in the field: the typing and its name go
  await p.keyboard.press('Escape');
  await p.waitForFunction(() => document.getElementById('name').value.endsWith(' Rechnung Nr. 17'), null, { timeout: 3000 }).catch(() => {});
  check((await p.locator('#name').inputValue()) === '2026-12-08 Beispiel AG Rechnung Nr. 17', `${lang} main: Escape brings the name back`);
  // a date half typed: no message yet, the name keeps the date it had
  await p.locator('#reviewBox input[data-key="date"]').focus();
  await p.keyboard.press('Control+A');
  await p.keyboard.type('2026-1');
  await p.waitForTimeout(700);
  check(await p.locator('#reviewBox .rerr').isHidden(), `${lang} main: a half typed date says nothing yet`);
  check((await p.locator('#name').inputValue()).startsWith('2026-12-08 '), `${lang} main: and keeps the date in the name`);
  await p.keyboard.press('Escape');
  check((await calls(p, 'review_set')).length === setsBefore, `${lang} main: still nothing taken`);
  // the large view counts and steps through the pages of the file: the blank back left out
  // is skipped, and named as left out when opened from the strip
  const pageText = (n, total) => t['viewer.page'].replace('{n}', n).replace('{total}', total);
  await p.locator('#strip .thumb').nth(0).dblclick();
  await p.waitForSelector('#viewer:not([hidden])');
  check((await p.locator('#vPage').textContent()) === pageText(1, 2), `${lang} viewer: "${pageText(1, 2)}"`);
  await p.locator('#vNext').click();
  check((await p.locator('#vPage').textContent()) === pageText(2, 2), `${lang} viewer: the next page skips the blank back`);
  check(await p.locator('#vNext').isDisabled(), `${lang} viewer: no page after the last one`);
  await p.locator('#vPrev').click();
  check((await p.locator('#vPage').textContent()) === pageText(1, 2), `${lang} viewer: back to the first`);
  await p.keyboard.press('Escape');
  await p.locator('#strip .thumb').nth(1).dblclick();
  await p.waitForSelector('#viewer:not([hidden])');
  check((await p.locator('#vPage').textContent()) === t['viewer.page_gone'], `${lang} viewer: a left-out page says so`);
  await p.locator('#vNext').click();
  check((await p.locator('#vPage').textContent()) === pageText(2, 2), `${lang} viewer: and steps on to the next page of the file`);
  await p.keyboard.press('Escape');
  await p.locator('#strip .thumb').nth(0).click();
  // Escape puts back what was typed and not taken yet
  await p.locator('#reviewBox input[data-key="subject"]').fill('Halb getippt');
  await p.locator('#reviewBox input[data-key="subject"]').press('Escape');
  check((await p.locator('#reviewBox input[data-key="subject"]').inputValue()) === READ.subject, `${lang} main: Escape undoes the typing`);
  // a date that is none: the message, the name stays
  await p.locator('#reviewBox input[data-key="date"]').fill('gestern');
  await p.locator('#reviewBox input[data-key="date"]').press('Enter');
  await p.waitForSelector('#reviewBox .rerr:not([hidden])');
  check((await p.locator('#reviewBox .rerr').textContent()).includes('gestern'), `${lang} main: a wrong date is said`);
  await p.locator('#reviewBox input[data-key="date"]').fill(READ.date);
  await p.locator('#reviewBox input[data-key="date"]').press('Enter');
  await p.waitForSelector('#reviewBox .rerr', { state: 'hidden' });
  if (shots) await p.screenshot({ path: join(shots, `main-review-${lang}.png`) });

  // Reset
  await p.locator('#reviewBox .rreset').click();
  await waitCall(p, 'review_reset');
  await p.waitForFunction(() => document.getElementById('name').value.includes('Musterwerke'));
  check(!(await p.locator('#reviewBox input[data-key="sender"]').evaluate((e) => e.closest('label').classList.contains('edited'))),
    `${lang} main: Reset brings back what was read`);

  // read again in English, with the turns shown, telling how far it is
  await p.locator('#rotate').click();
  await p.locator('#reviewBox select[data-lang]').selectOption('en-US');
  // the app answers after telling the progress once (see REVIEW)
  await p.evaluate(() => { window.__holdAgain = true; });
  await p.locator('#reviewBox .ragainbtn').click();
  await p.waitForFunction(() => typeof window.__readAgain === 'function');
  const progress = t['review.reading'].replace('{done}', '1').replace('{total}', '2');
  check((await p.locator('#reviewBox .rstate').textContent()) === progress, `${lang} main: "${progress}"`);
  check(await p.locator('#reviewBox .ragainbtn').isDisabled(), `${lang} main: one reading at a time`);
  await p.evaluate(() => window.__readAgain());
  await waitCall(p, 'review_read_again');
  const again = (await calls(p, 'review_read_again'))[0];
  check(JSON.stringify(again.order) === '[[1,90],[3,180]]' && again.language === 'en-US' && again.quick === false,
    `${lang} main: read again with the turns and the language ${JSON.stringify(again)}`);
  await p.waitForFunction(() => !document.querySelector('#reviewBox .ragainbtn').disabled);
  check((await p.locator('#reviewBox select[data-lang]').inputValue()) === 'en-US', `${lang} main: the language stays chosen`);

  // the hints on the thumbnails and "Check marked pages"
  await p.waitForSelector('#strip .thumb .flag');
  check((await p.locator('#strip .thumb .flag').count()) === 2, `${lang} main: two pages marked`);
  check((await p.locator('#strip .thumb').nth(0).getAttribute('title')).startsWith(t['mark.dark']), `${lang} main: the reason in the tooltip`);
  check((await p.locator('#strip .thumb').nth(2).getAttribute('aria-label')).includes(t['mark.turned'].replace('{deg}', '180')),
    `${lang} main: and for screen readers`);
  check((await p.locator('#checkMarked').textContent()) === t['mark.check'].replace('{n}', '2'), `${lang} main: "Check marked pages (2)"`);
  await p.locator('#checkMarked').focus();
  await p.keyboard.press('Enter');
  await p.waitForFunction(() => document.querySelectorAll('#strip .thumb').length === 2);
  check((await p.locator('#checkMarked').getAttribute('aria-pressed')) === 'true', `${lang} main: the filter is on`);
  check((await p.locator('#checkMarked').textContent()) === t['mark.all'], `${lang} main: "Show all pages"`);
  if (shots) await p.screenshot({ path: join(shots, `main-marks-${lang}.png`) });
  await p.locator('#checkMarked').click();
  await p.waitForFunction(() => document.querySelectorAll('#strip .thumb').length === 3);
  // blank pages kept: marked as well
  await p.evaluate(() => { ui.settings.drop_blank = false; render(); });
  await p.waitForFunction(() => document.querySelectorAll('#strip .thumb .flag').length === 3);
  check((await p.locator('#strip .thumb').nth(1).getAttribute('title')).startsWith(t['mark.blank']), `${lang} main: a blank page kept is marked`);
  await p.evaluate(() => { ui.settings.drop_blank = true; render(); });

  // a low window: the card scrolls, the save button stays in sight
  await p.setViewportSize({ width: 1280, height: 640 });
  await p.locator('.card.file').evaluate((e) => { e.scrollTop = 0; });
  const box = await p.locator('#saveBtn').boundingBox();
  check(box && box.y + box.height <= 640 && box.y > 0, `${lang} main: the save button in sight ${JSON.stringify(box)}`);
  if (shots) await p.screenshot({ path: join(shots, `main-low-${lang}.png`) });
  await p.setViewportSize({ width: 1280, height: 840 });

  // saving right after typing: the field goes to the app first
  await p.locator('#reviewBox input[data-key="sender"]').fill('Zuletzt GmbH');
  await p.locator('#saveBtn').click();
  await waitCall(p, 'save_pdf');
  const order = await p.evaluate(() => window.__mock.calls.map(([n]) => n).filter((n) => n === 'review_set' || n === 'save_pdf'));
  check(order[order.length - 1] === 'save_pdf' && order[order.length - 2] === 'review_set', `${lang} main: the field is taken before saving`);
  check((await calls(p, 'save_pdf'))[0].name.includes('Zuletzt GmbH'), `${lang} main: and the name has it`);
  check(errors.length === 0, `${lang} main: no script errors ${errors.join('; ')}`);
  await context.close();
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
  check(!(await p.locator('#fieldsWrap').evaluate((e) => e.open)), `${lang} quick: the fields wait folded`);
  check((await p.locator('#fieldsWrap summary').textContent()) === t['review.title'], `${lang} quick: under "${t['review.title']}"`);
  const asked = (await calls(p, 'review_get')).pop();
  check(asked.quick === true && JSON.stringify(asked.pages) === '[1,3]', `${lang} quick: for the small window's pages`);
  await p.locator('#fieldsWrap summary').focus();
  await p.keyboard.press('Enter');
  check(await p.locator('#fieldsWrap').evaluate((e) => e.open), `${lang} quick: opened by keyboard`);
  await p.locator('#fieldsBox input[data-key="sender"]').fill('Beispiel AG');
  await p.locator('#fieldsBox input[data-key="sender"]').press('Enter');
  await p.waitForFunction(() => document.getElementById('name').value.includes('Beispiel AG'));
  check((await calls(p, 'review_set'))[0].quick === true, `${lang} quick: corrected for the small window`);
  // a new view from the app (another quick-update) keeps the corrected name
  await p.evaluate(() => window.__mock.emit('quick-update', null));
  await p.waitForTimeout(100);
  check((await p.locator('#name').inputValue()).includes('Beispiel AG'), `${lang} quick: the name stays after an update`);
  const hint = t['mark.quick_many'].replace('{n}', '2');
  check((await p.locator('#marks').textContent()) === hint, `${lang} quick: "${hint}"`);
  check((await p.locator('#marks').getAttribute('title')).includes(t['mark.page'].replace('{n}', '2') + ': '), `${lang} quick: the pages in the tooltip`);
  if (shots) await p.screenshot({ path: join(shots, `quick-review-${lang}.png`) });
  await p.locator('#fieldsBox input[data-key="subject"]').fill('Mahnung');
  await p.locator('#save').click();
  await waitCall(p, 'quick_save');
  check((await calls(p, 'quick_save'))[0].name.includes('Mahnung'), `${lang} quick: the field is taken before saving`);
  check(errors.length === 0, `${lang} quick: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch();
try {
  for (const lang of ['de', 'en', 'fr', 'es', 'it']) {
    await main(browser, lang);
    await quick(browser, lang);
  }
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
