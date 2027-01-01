// The windows' buttons after saving (ui/after.js), headless in Chromium with a made-up app
// interface: nothing is saved, opened, mailed or printed, only the calls are recorded.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node after-save.mjs /tmp/shots'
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

// The made-up interface: answers per command (a value, or a function of the arguments that
// may throw), every call recorded in window.__mock.calls, events sent with window.__mock.emit.
function mockInterface(answers) {
  const calls = [];
  const handlers = {};
  const known = answers;
  window.__mock = {
    calls,
    emit: (name, payload) => (handlers[name] || []).forEach((f) => f({ payload })),
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, args || {}]);
        const a = known[cmd];
        if (a && a.__throw) throw a.__throw;
        if (a && a.__fn) return new Function('args', a.__fn)(args || {});
        return a === undefined ? null : JSON.parse(JSON.stringify(a));
      },
    },
    event: {
      listen: async (name, f) => {
        (handlers[name] = handlers[name] || []).push(f);
        return () => {};
      },
    },
  };
}

const PDF = '/home/test/Scans/Dokumente/2026-12-19 Dokument 3.pdf';

function saved(extra) {
  return {
    path: PDF, paths: [PDF], copies: [], documents: 1, sent: false, failed: false, missed: false,
    note: null, files: [PDF], pages: 3, profile: 'pdocs', print: false, ...extra,
  };
}

async function open(browser, page, lang, answers, size) {
  const t = texts(lang);
  const context = await browser.newContext({ viewport: size, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t },
    status: { state: 'connected', text: t['status.ready'], scanning: false, progress: null, scansnap_home: false, saving: false, device: null },
    ...answers,
  });
  await p.goto(pathToFileURL(join(ui, page)).href);
  return { p, t, errors, context };
}

const calls = (p, cmd) => p.evaluate((c) => window.__mock.calls.filter(([n]) => n === c).map(([, a]) => a), cmd);
const visible = (p, sel) => p.locator(sel).isVisible();

async function quick(browser, lang) {
  const noMail = texts(lang)['after.no_mail'];
  const { p, t, errors, context } = await open(browser, 'quick.html', lang, {
    quick_get: { saved: saved(), note: null, ocr: true, format: 'pdf', profile: 'Dokumente', automatic: false },
    after_run: { __fn: `if (args.action === 'email') throw ${JSON.stringify(noMail)}; return null;` },
  }, { width: 460, height: 540 });
  await p.waitForSelector('#doneAfter:not([hidden])');
  const labels = await p.locator('#doneAfter .afterrow button').allTextContents();
  check(JSON.stringify(labels) === JSON.stringify([t['recent.show_folder'], t['after.open_with'], t['after.email'], t['after.print']]),
    `${lang} quick: the four buttons ${JSON.stringify(labels)}`);
  check(!(await visible(p, '#doneAfter .afterask')), `${lang} quick: no question before a click`);
  if (shots) await p.screenshot({ path: join(shots, `quick-done-${lang}.png`) });

  await p.locator('#doneAfter .afterrow button', { hasText: t['after.email'] }).click();
  await p.waitForSelector('#doneAfter > .err:not([hidden])');
  const mail = await calls(p, 'after_run');
  check(mail.length === 1 && mail[0].action === 'email' && mail[0].files[0] === PDF && mail[0].profile === 'pdocs',
    `${lang} quick: e-mail asks the app with the file and the profile`);
  check((await p.locator('#doneAfter > .err').textContent()) === noMail, `${lang} quick: no mail program is said`);

  const printButton = p.locator('#doneAfter .afterrow button', { hasText: t['after.print'] });
  await printButton.click();
  const question = t['after.print_ask'].replace('{pages}', t['pages.many'].replace('{n}', '3'));
  check(await visible(p, '#doneAfter .afterask'), `${lang} quick: print asks first`);
  check((await p.locator('#doneAfter .afterask span').textContent()) === question, `${lang} quick: "${question}"`);
  check((await calls(p, 'after_run')).every((a) => a.action !== 'print'), `${lang} quick: nothing printed while asking`);
  if (shots) await p.screenshot({ path: join(shots, `quick-print-${lang}.png`) });
  await p.locator('#doneAfter .afterask button.outline').click();
  check(!(await visible(p, '#doneAfter .afterask')) && (await calls(p, 'after_run')).every((a) => a.action !== 'print'),
    `${lang} quick: cancel prints nothing`);
  await printButton.click();
  await p.locator('#doneAfter .afterask button.white').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n, a]) => n === 'after_run' && a.action === 'print'));
  check((await calls(p, 'after_run')).filter((a) => a.action === 'print').length === 1, `${lang} quick: one print per click`);

  await p.evaluate(() => window.__mock.emit('after-failed', 'Made-up failure'));
  check((await p.locator('#doneAfter > .err').textContent()) === 'Made-up failure', `${lang} quick: a failure by itself shows`);
  check(errors.length === 0, `${lang} quick: no script errors ${errors.join('; ')}`);
  await context.close();

  // the profile prints after saving: the question is there at once
  const asked = await open(browser, 'quick.html', lang, {
    quick_get: { saved: saved({ print: true, pages: 1 }), note: null, ocr: true, format: 'pdf', profile: 'Dokumente', automatic: false },
  }, { width: 460, height: 540 });
  await asked.p.waitForSelector('#doneAfter:not([hidden])');
  check(await visible(asked.p, '#doneAfter .afterask'), `${lang} quick: the profile's print asks at once`);
  check((await asked.p.locator('#doneAfter .afterask span').textContent()).includes(asked.t['pages.one']), `${lang} quick: one page`);
  check((await calls(asked.p, 'after_run')).length === 0, `${lang} quick: and prints nothing by itself`);
  if (shots) await asked.p.screenshot({ path: join(shots, `quick-print-at-once-${lang}.png`) });
  // a failure faster than the saved document
  const fast = await open(browser, 'quick.html', lang, {
    quick_get: { __fn: `return window.__late || null;` },
  }, { width: 460, height: 540 });
  await fast.p.waitForTimeout(200);
  await fast.p.evaluate((q) => { window.__mock.emit('after-failed', 'Made-up failure'); window.__late = q; window.__mock.emit('quick-update', null); },
    { saved: saved(), note: null, ocr: true, format: 'pdf', profile: 'Dokumente', automatic: false });
  await fast.p.waitForSelector('#doneAfter:not([hidden])');
  check((await fast.p.locator('#doneAfter > .err').textContent()) === 'Made-up failure', `${lang} quick: a fast failure is said too`);
  await fast.context.close();
  // two stacks came before an answer: asked once for both, and what is said is told
  const both = ['/s/a.pdf', PDF];
  for (const print of [true, false]) {
    const two = await open(browser, 'quick.html', lang, {
      quick_get: { saved: saved({ print: true, print_files: both, print_pages: 7 }), note: null, ocr: true, format: 'pdf', profile: 'Dokumente', automatic: false },
    }, { width: 460, height: 540 });
    await two.p.waitForSelector('#doneAfter .afterask:not([hidden])');
    check((await two.p.locator('#doneAfter .afterask span').textContent()).includes(t['pages.many'].replace('{n}', '7')), `${lang} quick: the pages of both stacks`);
    await two.p.locator('#doneAfter .afterask button').nth(print ? 0 : 1).click();
    await two.p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'print_answered'));
    const ran = await calls(two.p, 'after_run');
    check(JSON.stringify((await calls(two.p, 'print_answered')).map((a) => a.files)) === JSON.stringify([both])
      && JSON.stringify(ran.map((a) => [a.action, a.files])) === JSON.stringify(print ? [['print', both]] : []), `${lang} quick: ${print ? 'both are printed' : 'none is printed'}, once`);
    // the button later is about this document alone
    await two.p.locator('#doneAfter .afterrow button', { hasText: t['after.print'] }).click();
    check((await two.p.locator('#doneAfter .afterask span').textContent()).includes(t['pages.many'].replace('{n}', '3')), `${lang} quick: then only its own pages`);
    await two.context.close();
  }
  await asked.context.close();

  // sent to Paperless-ngx only: no file to hand on
  const sent = await open(browser, 'quick.html', lang, {
    quick_get: { saved: saved({ path: null, paths: [], files: [], sent: true }), note: null, ocr: true, format: 'pdf', profile: 'Dokumente', automatic: false },
  }, { width: 460, height: 540 });
  await sent.p.waitForSelector('#done:not([hidden])');
  check(!(await visible(sent.p, '#doneAfter')), `${lang} quick: no buttons without a file`);
  await sent.context.close();
}

async function main(browser, lang) {
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  const recent = [
    { id: 7, time: 1797000000, title: '2026-12-19 Dokument 3', profile: 'pdocs', profile_name: 'Dokumente', pages: 2, files: [PDF], copies: [], destination: 'folder', paperless_task: null, name: '2026-12-19 Dokument 3.pdf', folder: '/home/test/Scans/Dokumente', missing: false },
    { id: 6, time: 1796990000, title: 'Beleg', profile: 'preceipts', profile_name: 'Belege', pages: 1, files: [], copies: [], destination: 'paperless', paperless_task: 'task-1', name: 'Beleg', folder: '', missing: false },
  ];
  const { p, t, errors, context } = await open(browser, 'index.html', lang, {
    settings_get: s,
    is_set_up: true,
    suggested_name: '2026-12-19 Dokument 4',
    update_known: { version: null, notes: null, updated_from: null },
    main_ready: { pages: [], start_scan: false, show_recent: false },
    part_sizes: [],
    page_marks: [],
    target_choices: [],
    recent_list: recent,
    recent_rename: { ...recent[0], note: 'belege.csv' },
    save_pdf: { __fn: 'return window.__lateSave();' },
    pick_program: '/opt/werkzeuge/editor',
    profile_save: { __fn: `const s = ${JSON.stringify(s)}; s.profiles = s.profiles.map((q) => q.id === args.profile.id ? args.profile : q); return s;` },
  }, { width: 1280, height: 840 });
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);

  // the saved message of the main window
  await p.evaluate((r) => { ui.saved = r; render(); }, saved({ print: true }));
  await p.waitForSelector('#savedAfter:not([hidden])');
  check((await p.locator('#savedAfter .afterrow button').count()) === 4, `${lang} main: four buttons after saving`);
  check(await visible(p, '#savedAfter .afterask'), `${lang} main: the profile's print asks at once`);
  await p.evaluate(() => render());
  check(await visible(p, '#savedAfter .afterask'), `${lang} main: the question stays while the window renders`);
  if (shots) await p.screenshot({ path: join(shots, `main-saved-${lang}.png`) });
  await p.locator('#savedAfter .afterrow button', { hasText: t['after.open_with'] }).click();
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'after_run'));
  check((await calls(p, 'after_run'))[0].action === 'open_with', `${lang} main: open with`);

  await p.locator('#savedAfter .afterrow button', { hasText: t['after.email'] }).click();
  check((await calls(p, 'after_run')).at(-1).profile === 'pdocs', lang + ' main: saved profile for mail');

  await p.evaluate((r) => { ui.saved = r; render(); }, saved({
    documents: 2, files: [PDF, '/s/b.pdf'], file_profiles: ['letters', 'bills'],
  }));
  await p.locator('#savedAfter .afterrow button', { hasText: t['after.email'] }).click();
  check((await calls(p,'after_run')).at(-1).fileProfiles?.join(',') === 'letters,bills', lang + ' mixed profiles');

  // a failure faster than the answer about the saved document, with and without more pages waiting
  for (const more of [false, true]) {
    const shown = await p.evaluate(async ([r, more]) => {
      const page = (id) => ({ id, sheet: id, side: 'front', width: 1240, height: 1754, rotate: 0, blank: false });
      ui.saved = null; ui.view = 'main';
      addPages({ pages: [page(91)], error: null, profile: 'pdocs', cancelled: false });
      document.getElementById('name').value = 'Dokument';
      const real = window.__TAURI__.core.invoke;
      window.__lateSave = () => { window.__mock.emit('after-failed', 'Made-up failure'); if (more) addPages({ pages: [page(92)], error: null, profile: 'pdocs', cancelled: false }); return { saved: r, error: null, done: [] }; };
      await save();
      return [document.querySelector('#savedAfter > .err')?.textContent, document.getElementById('bannerText').textContent, ui.pages.length];
    }, [saved(), more]);
    check(more ? shown[1] === 'Made-up failure' && shown[2] === 1 : shown[0] === 'Made-up failure' && shown[2] === 0, `${lang} main: a fast failure is said, more pages ${more}: ${JSON.stringify(shown)}`);
    await p.evaluate(() => { ui.pages = []; ui.banner = ''; render(); });
  }

  // settings: the notification switch
  await p.evaluate(() => openSettings());
  await p.locator('#tabs [data-tab="scanner"]').click();
  await p.waitForSelector('#notifySaved');
  check(await p.locator('#notifySaved').isChecked(), `${lang} settings: notification on by default`);
  await p.locator('#notifySaved').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'settings_set'));
  const set = (await calls(p, 'settings_set')).pop();
  check(set.settings.notify_saved === false, `${lang} settings: switched off`);

  // the profile editor: "After saving"
  await p.evaluate(() => openEditor({ ...ui.settings.profiles[0] }));
  await p.waitForSelector('#profEdit:not([hidden])');
  const options = await p.locator('#peAfter option').allTextContents();
  check(JSON.stringify(options) === JSON.stringify([t['after.nothing'], t['after.open'], t['recent.show_folder'],
    t['after.open_with'], t['after.email'], t['after.print']]), `${lang} editor: the six choices`);
  check((await p.locator('#peAfter').inputValue()) === 'nothing', `${lang} editor: nothing by default`);
  check(!(await visible(p, '#peProgramBox')), `${lang} editor: no program without "Open with"`);
  await p.locator('#peAfter').selectOption('email');
  check((await p.locator('#peAfterHint').textContent()) === t['after.email_hint'], `${lang} editor: e-mail hint`);
  await p.locator('#peAfter').selectOption('print');
  check((await p.locator('#peAfterHint').textContent()) === t['after.print_hint'], `${lang} editor: print hint`);
  await p.locator('#peAfter').selectOption('open_with');
  check(await visible(p, '#peProgramBox'), `${lang} editor: the program field`);
  check(await p.locator('#peProgram').evaluate((e) => e.readOnly), `${lang} editor: the program is chosen, not typed`);
  await p.locator('#peSave').click();
  check((await p.locator('#peError').textContent()) === t['after.program_none'] && (await calls(p, 'profile_save')).length === 0,
    `${lang} editor: no program, no saving`);
  await p.locator('#peProgramPick').click();
  await p.waitForFunction(() => document.getElementById('peProgram').value !== '');
  if (shots) {
    await p.locator('#peAfterBox').scrollIntoViewIfNeeded();
    await p.screenshot({ path: join(shots, `editor-${lang}.png`) });
  }
  await p.locator('#peSave').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'profile_save'));
  const stored = (await calls(p, 'profile_save'))[0].profile;
  check(stored.after_save === 'open_with' && stored.open_with === '/opt/werkzeuge/editor', `${lang} editor: stored with the program`);

  await p.evaluate(() => openEditor({ ...ui.settings.profiles[0] }));
  const to = p.locator('#peEmailTo');
  check(!(await to.isVisible()), lang + ' hidden for open with');
  await p.locator('#peAfter').selectOption('email');
  check(await to.isVisible(), lang + ' recipients shown');
  if (await to.isVisible()) {
    await to.fill('bad address');
    await p.locator('#peSave').click();
    check(await p.locator('#peError').textContent() === t['after.invalid_email'] && (await calls(p,'profile_save')).length === 1,
      lang + ' invalid address blocked');
    const list = "o'neil+test@bücher.example; b@example.org, c@example.org,";
    check(await p.evaluate(() => ["a!$*=^_~@example.org;", "a@example.org, "].every(validRecipients)
      && ["a@example.org;,", ";", "a?bcc@example.org", "a#bad@example.org", "a%0a@example.org",
        "a@bücher.example/other", "a@bücher.example:443", "a@bücher.example@other.org"].every((v) => !validRecipients(v))),
    lang + ' address syntax');
    await to.fill(list);
    check(!(await visible(p, '#peError')),lang + ' corrected address clears warning');
    if (shots) await p.screenshot({path:join(shots,'recipients-' + lang + '.png')});
    await p.locator('#peSave').click();
    const profile = (await calls(p,'profile_save')).at(-1).profile;
    check(profile.email_to === list, lang + ' recipients saved');
    await p.evaluate((v) => openEditor(v),profile);
    check(await to.inputValue() === list, lang + ' recipients restored');
    await to.fill('');
    await p.locator('#peAfter').selectOption('nothing');
    await p.locator('#peSave').click();
    check((await calls(p,'profile_save')).at(-1).profile.email_to === '',lang + ' recipients cleared');
  } else await p.evaluate(() => closeEditor());

  // recently saved: the same actions per entry
  await p.evaluate(() => openRecent());
  await p.waitForSelector('#recentList .rrow');
  const rows = p.locator('#recentList .rrow');
  const first = rows.nth(0).locator('.after .afterrow button');
  check(JSON.stringify(await first.allTextContents()) === JSON.stringify([t['after.open_with'], t['after.email'], t['after.print']]),
    `${lang} recent: open with, e-mail, print`);
  check((await rows.nth(1).locator('.after').count()) === 0, `${lang} recent: none for a document without a file`);
  await first.filter({ hasText: t['after.print'] }).click();
  check((await rows.nth(0).locator('.afterask span').textContent()).includes(t['pages.many'].replace('{n}', '2')), `${lang} recent: asks with its pages`);
  if (shots) await p.screenshot({ path: join(shots, `recent-${lang}.png`) });
  await rows.nth(0).locator('.afterask button.white').click();
  await p.waitForFunction(() => window.__mock.calls.some(([n]) => n === 'recent_after'));
  const r = (await calls(p, 'recent_after'))[0];
  check(r.id === 7 && r.action === 'print', `${lang} recent: prints entry 7 after the question`);
  // renamed, but the receipts list could not follow: the row says so and the edit box closes
  await rows.nth(0).locator('.ractions button').filter({ hasText: t['recent.rename'] }).click();
  await rows.nth(0).locator('.redit button.white').click();
  await rows.nth(0).locator('.err:not([hidden])').waitFor();
  check((await rows.nth(0).locator('.err:not([hidden])').textContent()) === 'belege.csv', `${lang} recent: says what could not follow a rename`);
  check((await rows.nth(0).locator('.redit').count()) === 0, `${lang} recent: the edit box closes all the same`);
  check(errors.length === 0, `${lang} main: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch();
try {
  for (const lang of ['de', 'en', 'fr', 'es', 'it']) {
    await quick(browser, lang);
    await main(browser, lang);
  }
} finally {
  await browser.close();
}
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
