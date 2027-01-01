// The web interface of the service in a headless Chromium: pairs, scans, checks the pages, saves and
// looks at the document, all with the keyboard; in dark and light and in every language it looks
// for controls without a name and for text that stands out too little. It starts the service with
// its test scanner, on 127.0.0.1 and in a folder of its own, which it removes again.
//
//   cargo build -p lectoscan-service --features fake
//   node tools/app-test/web.mjs target/debug/lectoscan-service [folder for screenshots]
//
// Needs Playwright (`npm i --no-save playwright` in this folder). Exit code 1 when a check fails.

import { spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { chromium } from 'playwright';
import { faults, recordClicks } from './mock/faults.mjs';

const [program, shots] = process.argv.slice(2);
if (!program) {
  console.error('web.mjs <lectoscan-service built with --features fake> [folder for screenshots]');
  process.exit(2);
}
if (shots) mkdirSync(shots, { recursive: true });
const PORT = Number(process.env.WEB_TEST_PORT) || 18766;
const dir = mkdtempSync(join(tmpdir(), 'lectoscan-web-'));

let failed = 0;
function check(ok, what) {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
}
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

// two made-up pages for the test scanner, whose own ones are no real pictures
const images = join(dir, 'images');
mkdirSync(images);
let browser = await chromium.launch();
{
  const p = await browser.newPage({ viewport: { width: 827, height: 1169 } });
  for (const side of [1, 2, 3]) {
    await p.setContent(`<body style="margin:80px;font:24px sans-serif;background:#fff"><h1>Sample letter, page ${side}</h1>${'<p>Dear reader, this page is made up for a test.</p>'.repeat(12)}`);
    await p.screenshot({ path: join(images, `${side}.jpg`), type: 'jpeg' });
  }
}

// a letter as another program scans it: a PDF with a picture and no text
const scanned = join(dir, 'Letter.pdf');
{
  const p = await browser.newPage();
  const jpeg = readFileSync(join(images, '1.jpg')).toString('base64');
  await p.setContent(`<body style="margin:0"><img style="width:100%" src="data:image/jpeg;base64,${jpeg}">`);
  await p.pdf({ path: scanned, format: 'A4', pageRanges: '1' });
}

let log = '';
function start() {
  const s = spawn(resolve(program), ['--config', dir, '--scans', join(dir, 'scans'), 'run', '--escl', 'off'], {
    env: {
      ...process.env, LECTOSCAN_FAKE: '1', LECTOSCAN_FAKE_PAPER: '2', LECTOSCAN_FAKE_SLOW: '1500', LECTOSCAN_FAKE_IMAGES: images, LECTOSCAN_WEB: 'on', LECTOSCAN_WEB_PORT: String(PORT),
    },
  });
  s.stdout.on('data', (d) => { log += d; });
  s.stderr.on('data', (d) => { log += d; });
  return s;
}
async function kill(s) {
  const gone = new Promise((r) => { s.once('exit', r); });
  s.kill('SIGKILL');
  await gone;
}
let service = start();

try {
  let code;
  for (let i = 0; i < 60 && !code; i++) {
    await wait(250);
    code = (log.match(/password: ([A-Z0-9]{4}-[A-Z0-9]{4})/) || [])[1];
  }
  if (!code) throw new Error(`the service did not start:\n${log}`);
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: 'en-US', colorScheme: 'dark' });
  const p = await context.newPage();
  p.setDefaultTimeout(15000);
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(recordClicks);
  await p.goto(`http://127.0.0.1:${PORT}/`);

  // both colour schemes: faults and, if wanted, a picture
  const look = async (what) => {
    for (const colorScheme of ['dark', 'light']) {
      await p.emulateMedia({ colorScheme });
      await wait(150);
      if (shots) await p.screenshot({ path: join(shots, `${what.replace(/\W+/g, '-')}-${colorScheme}.png`), fullPage: true });
      const found = await faults(p);
      check(!found.length, `${what}, ${colorScheme}${found.map((f) => `\n     ${f}`).join('')}`);
    }
  };
  const focus = () => p.evaluate(() => {
    const a = document.activeElement;
    return `${a.className}|${a.dataset.key || a.id || a.tagName}`;
  });
  const press = async (selector) => { await p.focus(selector); await p.keyboard.press('Enter'); };

  await p.waitForSelector('#v-setup:not([hidden])');
  await look('setup');
  const names = await p.evaluate(() => {
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    const open = [];
    while (walk.nextNode()) {
      const e = walk.currentNode.parentElement;
      if (walk.currentNode.data.includes('Lectoscan') && e.translate && e.tagName !== 'NOSCRIPT') open.push(walk.currentNode.data);
    }
    return open;
  });
  check(!names.length, `the browser leaves the name Lectoscan alone ${names.join(' | ')}`);
  await p.fill('#code', code);
  for (const f of await p.locator('#v-setup input[type=password]').all()) await f.fill('made-up-word');
  await p.keyboard.press('Enter');
  await p.waitForSelector('#v-pair:not([hidden])');
  await p.waitForFunction(() => !document.getElementById('pairGo').disabled);
  await look('pair');
  for (let i = 0; i < 12 && await p.locator('#v-pair').isVisible(); i++) {
    if (await p.locator('#pairGo').isVisible() && await p.locator('#pairGo').isEnabled()) await press('#pairGo');
    await wait(1000);
  }
  await p.waitForFunction(() => !document.getElementById('scan').disabled);

  await p.focus('#review');
  await p.keyboard.press('Space');
  await press('#scan');
  await p.waitForSelector('#draft:not([hidden])');
  await wait(800);
  check((await focus()).startsWith('sheet'), `after the scan the first page has the focus: ${await focus()}`);
  await look('pages to check');
  await p.locator('#leaves li').nth(1).locator('button[data-key$=back]').focus();
  await p.keyboard.press('Enter');
  await wait(400);
  check((await focus()).startsWith('sheet'), `a page moved to the front keeps the focus: ${await focus()}`);
  // a change that does not reach the service
  await p.route('**/api/draft', (r) => (r.request().method() === 'POST' ? r.abort() : r.continue()));
  await p.locator('#leaves li').first().locator('button[data-key$=keep]').click();
  await p.click('#draftSave');
  await wait(500);
  await p.unroute('**/api/draft');
  check(await p.locator('#draft').isVisible(), 'a change that did not arrive stops Save');
  await p.waitForFunction(() => !document.querySelector('#leaves li.out'));
  await p.fill('#draftName', 'Sample');
  await press('#draftSave');
  await p.waitForSelector('#recent:not([hidden]) .doc');
  await wait(400);
  const beside = await p.evaluate(() => document.activeElement.closest('#pick, #scan') !== null);
  check(beside, `after saving Scan or the profile has the focus: ${await focus()}`);

  // a finished PDF gets its text and comes back; a second time there is nothing to add
  const said = async (file) => {
    await p.setInputFiles('#pdfFiles', file);
    await p.waitForFunction(() => document.getElementById('pdfPick').textContent === strings['pdf_text.button'] && document.getElementById('pdfNote').textContent);
    return p.locator('#pdfNote').textContent();
  };
  const coming = p.waitForEvent('download', { timeout: 60000 }).catch(() => null);
  p.setDefaultTimeout(60000);
  const first = await said(scanned);
  if (first.includes('No text recognition')) {
    console.log('skip the text of a finished PDF: no text recognition here');
  } else {
    check(first === 'Letter.pdf: text added on 1 of 1 pages', `a finished PDF gets its text: ${first}`);
    const got = await coming;
    check(got?.suggestedFilename() === 'Letter (searchable).pdf', `and is downloaded: ${got?.suggestedFilename()}`);
    const again = join(dir, 'again.pdf');
    await got.saveAs(again);
    check(readFileSync(again).subarray(0, readFileSync(scanned).length).equals(readFileSync(scanned)), 'the original is in it unchanged');
    const second = await said(again);
    check(second === 'again.pdf: has text already', `the new file has its text: ${second}`);
  }
  const wrong = await said({ name: 'note.pdf', mimeType: 'application/pdf', buffer: Buffer.from('no pdf') });
  check(wrong === 'note.pdf: This is no PDF file', `another file is refused: ${wrong}`);
  p.setDefaultTimeout(15000);
  await look('text for a PDF');

  await press('.doc button');
  await p.waitForSelector('#viewer:not([hidden])');
  const page = async () => Number((await p.locator('#page').getAttribute('src')).split('/').pop());
  const turned = [await page()];
  for (const key of ['ArrowLeft', 'ArrowRight', 'ArrowRight', 'ArrowLeft']) {
    await p.keyboard.press(key);
    turned.push(await page());
  }
  check(turned.join() === '1,1,2,3,2', `the arrow keys turn the pages: ${turned}`);
  for (let i = 0; i < 9; i++) await p.keyboard.press('ArrowRight');
  check(await p.locator('#next').isDisabled(), `and stop at the last one: ${await page()}`);
  await p.waitForFunction(() => document.getElementById('page').naturalWidth > 0);
  check(await p.locator('#page').isVisible(), 'the page is shown');
  await look('document');
  await press('#back');
  check(await p.evaluate(() => !!document.activeElement.closest('.doc')), 'back: the document has the focus again');
  await p.keyboard.press('ArrowRight');

  // two documents as one ZIP; Delete asks once more and leaves the others alone
  await p.focus('#pickAll');
  await p.keyboard.press('Space');
  const all = await p.locator('#docs .doc').count();
  check((await p.locator('#pickedCount').textContent()) === `${all} selected`, `all chosen: ${await p.locator('#pickedCount').textContent()}`);
  await look('documents chosen');
  await press('#pickedDelete');
  await p.waitForFunction(() => !document.getElementById('deleteHint').hidden);
  await wait(300);
  check(await p.locator('#docs .doc').count() === all && (await focus()).endsWith('|pickedDelete'), `one click deletes nothing: ${await focus()}`);
  await look('really delete');
  await p.click('#pickAll');
  check(await p.locator('#deleteHint').isHidden() && await p.locator('#pickedDelete').isHidden(), 'nothing chosen, nothing to delete');

  await p.click('#nav [data-go=profiles]');
  for (const t of ['tPl', 'tDav', 'tS3']) await p.check(`#${t}`);
  await look('profiles');
  await p.selectOption('#pSplit', 'pages');
  check(await p.locator('#pSplitPages').isVisible() && await p.locator('#pSplitHint').isVisible(), 'splitting every few pages asks how many');
  await p.selectOption('#pSplit', 'content');
  check(/letterhead/.test(await p.locator('#pSplitHint').textContent()) && await p.locator('#pSplitPages').isHidden(), 'splitting by the text says how');
  await look('splitting');
  await p.selectOption('#pFormat', 'jpeg');
  check(await p.locator('#pSplit').isHidden() && await p.locator('#pSplitHint').isHidden(), 'JPEG files are never split');
  await p.selectOption('#pFormat', 'pdf');
  await p.click('#nav [data-go=settings]');
  await look('settings');
  // a scanner of another maker by its address: only one of this network is asked
  await p.fill('#oAt', 'printer.example');
  await press('#oForm button.main');
  await p.waitForFunction(() => document.getElementById('oNote').classList.contains('bad'));
  check(await p.locator('#oUse').inputValue() === '', 'a name is no address: the ScanSnap stays');
  await p.fill('#oAt', '');

  // cancelled while the first sheet is fed: it is finished and saved, the second one stays in
  await p.click('#nav [data-go=scan]');
  await p.waitForFunction(() => !document.getElementById('scan').disabled);
  check(await p.locator('#scanCancel').isHidden(), 'nothing runs, nothing to cancel');
  if (await p.isChecked('#review')) await p.uncheck('#review');
  const sofar = await p.locator('.doc').count();
  await press('#scan');
  await p.waitForSelector('#scanCancel:not([hidden])');
  if (shots) await p.screenshot({ path: join(shots, 'scan-runs.png') });
  await wait(500);
  let asked = 0;
  await p.route('**/api/scan/cancel', (r) => { asked++; return r.continue(); });
  await p.evaluate(() => { const b = document.getElementById('scanCancel'); b.click(); b.click(); });
  const now = await p.evaluate(() => [document.getElementById('scanCancel').disabled, document.getElementById('scan').textContent === T('scan.cancelling')]);
  check(now.every(Boolean), `Cancel: at once it says so and takes no more clicks: ${now}`);
  if (shots) await p.screenshot({ path: join(shots, 'scan-cancelled.png') });
  await p.waitForFunction(() => document.getElementById('note').textContent === 'Scan cancelled. The pages so far are kept');
  await p.waitForFunction((n) => document.querySelectorAll('.doc').length === n + 1, sofar);
  check(asked === 1 && await p.locator('#scanCancel').isHidden(), `the sheet so far is saved, asked ${asked} time(s)`);
  await p.unroute('**/api/scan/cancel');
  // the iX100 waits for another sheet: finished, not cancelled
  await p.route('**/api/state', async (route) => {
    const r = await route.fetch();
    const body = await r.json();
    body.live = { ...body.live, running: true, cancel: { id: 999, asked: false, finish: true } };
    await route.fulfill({ response: r, json: body });
  });
  await p.waitForFunction(() => document.getElementById('scanCancel').textContent === 'Finish');
  const waits = await p.locator('#statusText').textContent();
  check(waits === 'Waiting for the next sheet …', `between two sheets: ${waits}`);
  await look('between two sheets');
  await p.unroute('**/api/state');
  await p.waitForSelector('#scanCancel', { state: 'hidden' });
  // more pages for a scan looked at: Cancel is there too, the pages stay
  await p.check('#review');
  await p.waitForFunction(() => !document.getElementById('scan').disabled);
  await press('#scan');
  await p.waitForSelector('#draft:not([hidden])');
  const leaves = await p.locator('#leaves li').count();
  await p.waitForFunction(() => !document.getElementById('draftMore').disabled);
  await press('#draftMore');
  await p.waitForSelector('#draftCancel:not([hidden])');
  await wait(500);
  await p.click('#draftCancel');
  await p.waitForFunction((n) => document.querySelectorAll('#leaves li').length > n, leaves);
  await p.waitForSelector('#draftCancel', { state: 'hidden' });
  check(true, 'more pages cancelled: those so far are added');
  await p.waitForFunction(() => !document.getElementById('draftSave').disabled);
  await press('#draftSave');
  await p.waitForSelector('#draft', { state: 'hidden' });
  await p.waitForFunction((n) => document.querySelectorAll('.doc').length === n + 2, sofar);

  // the power goes while pages wait to be looked at: they are saved at the next start
  await p.waitForFunction(() => !document.getElementById('scan').disabled);
  const saved = await p.locator('.doc').count();
  if (!await p.isChecked('#review')) await p.check('#review');
  await press('#scan');
  await p.waitForSelector('#draft:not([hidden])');
  await kill(service);
  service = start();
  for (let i = 0; i < 60; i++) {
    await wait(250);
    if (await p.goto(`http://127.0.0.1:${PORT}/`).then(() => true, () => false)) break;
  }
  await wait(500);
  if (await p.locator('#v-login').isVisible()) {
    await p.fill('#v-login input[type=password]', 'made-up-word');
    await p.keyboard.press('Enter');
  }
  await p.waitForSelector('#rescued:not([hidden])', { timeout: 60000 });
  const told = await p.locator('#rescued p').textContent();
  check(/Pages saved now: [1-9]/.test(told), `after a crash: ${told}`);
  await p.waitForFunction((n) => document.querySelectorAll('.doc').length === n + 1, saved);
  check(true, 'the scan is among the saved documents');
  await look('after a crash');
  // as if it had ended in the middle of the scan
  await p.route('**/api/state', async (route) => {
    const r = await route.fetch();
    const body = await r.json();
    if (body.rescued) body.rescued.cut = true;
    await route.fulfill({ response: r, json: body });
  });
  await p.waitForFunction(() => /sheets may be missing/.test(document.querySelector('#rescued p').textContent));
  check(true, 'a scan cut short says that sheets may be missing');
  await p.unroute('**/api/state');
  await press('#rescuedOk');
  await p.waitForSelector('#rescued', { state: 'hidden' });

  // the NAS is away: the scan is in `unsaved`, and waits until the folder is back
  const scans = join(dir, 'scans');
  const away = () => { renameSync(scans, `${scans}-away`); writeFileSync(scans, 'away'); };
  const back = () => { rmSync(scans); renameSync(`${scans}-away`, scans); };
  const count = (folder) => readdirSync(folder, { recursive: true }).filter((n) => n.endsWith('.pdf')).length;
  const scanAway = async (n) => {
    await p.waitForFunction(() => !document.getElementById('scan').disabled);
    await press('#scan');
    await p.waitForFunction((k) => document.querySelectorAll('#unsentList .doc').length === k, n);
    await p.waitForFunction(() => document.getElementById('note').textContent);
  };
  if (await p.isChecked('#review')) await p.uncheck('#review');
  away();
  await scanAway(1);
  check(count(join(dir, 'unsaved')) === 1, 'the NAS is away: the scan is in the folder unsaved');
  const said2 = await p.locator('#note').textContent();
  check(/^Not saved yet: .*tries again by itself/.test(said2), `and the page says that it is tried again: ${said2}`);
  await look('a document waits');
  const [kept] = await Promise.all([p.waitForEvent('download'), press('#unsentList [data-key^=file]')]);
  check(/\.pdf$/.test(kept.suggestedFilename()), `it can be downloaded: ${kept.suggestedFilename()}`);
  back();
  const before = count(scans);
  await press('#unsentList [data-key^=now]');
  await p.waitForSelector('#unsent', { state: 'hidden' });
  check(count(scans) === before + 1, 'Try now: the folder has it');
  away();
  await scanAway(1);
  await press('#unsentList [data-key^=drop]');
  await p.waitForFunction(() => /Really/.test(document.querySelector('#unsentList [data-key^=drop]').textContent));
  await wait(300);
  check(await p.locator('#unsentList .doc').count() === 1 && (await focus()).includes('drop'), `one click throws nothing away: ${await focus()}`);
  await p.keyboard.press('Enter');
  await p.waitForSelector('#unsent', { state: 'hidden' });
  check(true, 'the second one does');
  await scanAway(1);

  // two of the documents: as one ZIP, then deleted
  for (const n of [0, 1]) await p.locator('#docs .doc input').nth(n).check();
  const [zip] = await Promise.all([p.waitForEvent('download'), press('#pickedLoad')]);
  const zipped = join(dir, 'several.zip');
  await zip.saveAs(zipped);
  const names2 = readFileSync(zipped).toString('latin1').split('PK\x01\x02').length - 1;
  check(zip.suggestedFilename() === 'Lectoscan.zip' && names2 === 2, `two documents in one ZIP: ${zip.suggestedFilename()}, ${names2}`);
  const [listed, there] = [await p.locator('#docs .doc').count(), count(dir)];
  await press('#pickedDelete');
  await p.waitForFunction(() => /Really/.test(document.getElementById('pickedDelete').textContent));
  await wait(300);
  await p.keyboard.press('Enter');
  await p.waitForFunction((n) => document.querySelectorAll('#docs .doc').length === n, listed - 2);
  check(count(dir) === there - 2, `two files deleted: ${there} before, ${count(dir)} after`);

  // every language: its texts, and everything fits on a phone
  const languages = await p.locator('#sLang option').evaluateAll((l) => l.map((o) => o.value));
  for (const lang of languages) {
    await p.setViewportSize({ width: 1280, height: 900 });
    await p.click('#nav [data-go=settings]');
    await wait(500); // the settings arrive and fill the form
    await p.selectOption('#sLang', lang);
    await p.locator('#v-settings form button.main').first().click();
    await p.waitForFunction((l) => document.documentElement.lang === l, lang);
    await p.setViewportSize({ width: 360, height: 760 });
    for (const view of ['scan', 'profiles', 'settings']) {
      await p.click(`#nav [data-go=${view}]`);
      await look(`phone ${view} ${lang}`);
      const wide = await p.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      check(wide <= 0, `${lang}: ${view} fits a phone (${wide} px too wide)`);
    }
  }
  back();
  check(!errors.length, `no errors in the scripts ${errors.join('; ')}`);
} catch (e) {
  check(false, String(e.message).slice(0, 800));
} finally {
  await browser?.close();
  await kill(service);
  rmSync(dir, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
