// Text for finished PDFs in the main window (the page "Recently saved"), headless in Chromium with a
// made-up app interface: several files one after the other, the buttons of a new file, a refused
// one, and Cancel. Nothing is read or saved, only the calls are recorded.
//
// In the Playwright container (any system, no Lectoscan needed): see review.mjs.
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

const browser = await chromium.launch();
for (const lang of ['en', 'de', 'fr', 'es', 'it']) {
  const t = JSON.parse(readFileSync(join(repo, `crates/lectoscan-app/locales/${lang}.json`), 'utf8'));
  const context = await browser.newContext({ viewport: { width: 1000, height: 640 } });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t },
    status: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false, device: null },
    ocr_languages: { system: 'windows', installed: [], missing: [] },
    settings_get: { ...settings, language: lang },
    is_set_up: true,
    update_known: { version: null, notes: null, updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false },
    part_sizes: [],
    target_choices: [],
    recent_list: [],
    pdf_text_pick: ['C:\\Scans\\Letter.pdf', '/home/test/note.pdf', '/home/test/long.pdf'],
    pdf_text_read: { __fn: `
      if (args.path.endsWith('Letter.pdf')) return { path: 'C:\\\\Scans\\\\Letter 2.pdf', text: 'Letter.pdf: done' };
      if (args.path.endsWith('note.pdf')) throw 'note.pdf: refused';
      return new Promise((_, no) => { window.__end = () => no('long.pdf: stopped'); });` },
    pdf_text_stop: { __fn: 'window.__end();' },
  });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  await p.click('#toRecent');
  check((await p.locator('#pdfText').textContent()) === t['pdf_text.button'], `${lang}: the button is there`);
  await p.click('#pdfText');
  await p.waitForFunction(() => window.__end);
  const rows = await p.locator('#pdfTextList .rinfo').allTextContents();
  check(rows.join('|') === `Letter.pdf: done|note.pdf: refused|${t['pdf_text.reading'].replace('{name}', 'long.pdf')}`, `${lang}: one after the other: ${rows}`);
  check(await p.locator('#pdfTextList button').count() === 2, `${lang}: only the new file has buttons`);
  if (shots) await p.screenshot({ path: join(shots, `pdf-text-${lang}.png`) });
  await p.locator('#pdfTextList button').nth(1).click();
  const shown = await p.evaluate(() => window.__mock.calls.find(([c]) => c === 'pdf_text_show')?.[1].path);
  check(shown === 'C:\\Scans\\Letter 2.pdf', `${lang}: it is shown in its folder`);
  check((await p.locator('#pdfText').textContent()) === t['common.cancel'], `${lang}: the button cancels now`);
  await p.click('#pdfText');
  await p.waitForFunction((b) => document.getElementById('pdfText').textContent === b, t['pdf_text.button']);
  check((await p.locator('#pdfTextList .err').last().textContent()) === 'long.pdf: stopped', `${lang}: cancelled`);
  check(!errors.length, `${lang}: no errors in the script ${errors.join('; ')}`);
  await context.close();
}
await browser.close();
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
