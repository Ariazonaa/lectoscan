// S3 storage among a profile's targets, headless in Chromium with a made-up app interface (as
// webdav.mjs): adding it, what is missing, testing the connection, saving, opened again without
// the secret key, and what the main window says before and after saving. Nothing is sent anywhere.
//
// In the Playwright container (any system, no Lectoscan needed):
//   docker run --rm -v "$PWD:/src" -w /src/tools/app-test/mock mcr.microsoft.com/playwright:v1.66.1-noble \
//     sh -c 'npm i --no-save --no-audit --no-fund playwright@1.66.1 >/dev/null && node s3.mjs /tmp/shots'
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

function mockInterface(init) {
  const calls = [];
  const stored = init.settings;
  let password = false;
  window.__mock = { calls };
  const answer = {
    i18n: () => init.i18n,
    status: () => ({ state: 'connected', text: '', scanning: false, progress: null, scansnap_home: false, saving: false, device: null }),
    settings_get: () => stored,
    is_set_up: () => true,
    update_known: () => ({ version: null, notes: null, updated_from: null }),
    main_ready: () => ({ pages: [], start_scan: false, show_recent: false }),
    suggested_name: () => '2026-12-22 Dokument 4',
    part_sizes: () => [],
    target_choices: () => [],
    page_marks: () => [],
    recent_list: () => [],
    profile_has_s3_secret: () => password,
    s3_check: ({ place }) => { if (place.key_id === 'falsch') throw init.refused; return init.works; },
    profile_save: ({ profile, s3Secret }) => {
      password = password || !!s3Secret;
      const i = stored.profiles.findIndex((p) => p.id === profile.id);
      stored.profiles[i] = profile;
      return stored;
    },
  };
  window.__TAURI__ = {
    core: {
      invoke: async (cmd, args) => {
        calls.push([cmd, args || {}]);
        const f = answer[cmd];
        return f ? JSON.parse(JSON.stringify(f(args || {}) ?? null)) : null;
      },
    },
    event: { listen: async () => () => {} },
  };
}

async function run(browser, lang) {
  const t = texts(lang);
  const s = JSON.parse(JSON.stringify(settings));
  s.language = lang;
  // as stored by a version without S3
  const first = s.profiles.find((p) => p.format !== 'jpeg' && !p.automatic);
  s.profile = first.id;
  first.targets = [{ kind: 'folder', path: 'D:\\Scans' }];
  first.folder = 'D:\\Scans';
  first.destination = 'folder';
  const context = await browser.newContext({ viewport: { width: 1280, height: 840 }, deviceScaleFactor: 1 });
  const p = await context.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e)));
  await p.addInitScript(mockInterface, {
    i18n: { lang, strings: t }, settings: s, works: t['webdav.check_ok'], refused: t['s3.error.key_refused'],
  });
  await p.goto(pathToFileURL(join(ui, 'index.html')).href);
  await p.waitForFunction(() => typeof ui !== 'undefined' && ui.settings);
  const calls = (name) => p.evaluate((n) => window.__mock.calls.filter(([c]) => c === n).map(([, a]) => a), name);
  const says = (id, want) => p.waitForFunction(([i, w]) => document.getElementById(i).textContent === w, [id, want], { timeout: 5000 })
    .then(() => true, () => false);
  const edit = () => p.evaluate((id) => {
    openSettings();
    openEditor({ ...ui.settings.profiles.find((x) => x.id === id) });
  }, first.id);

  await edit();
  const box = p.locator('#peS3');
  check(!(await box.isVisible()), `${lang}: not there until it is added`);
  await p.locator('#peAddS3').click();
  check(await box.isVisible() && !(await p.locator('#peAddS3').isVisible()), `${lang}: added once`);
  check(await p.locator('#peTargets').getByText(t['targets.s3'], { exact: true }).isVisible(), `${lang}: in the list of targets`);

  // what is missing, one after the other
  await p.locator('#peSave').click();
  check(await says('peError', t['s3.error.no_url']), `${lang}: asks for the address`);
  await p.locator('#peS3Url').fill('http://nas.example:9000');
  check(await p.locator('#peS3Http').isVisible(), `${lang}: warns about http`);
  await p.locator('#peS3Url').fill('https://s3.eu-central-1.amazonaws.com');
  check(!(await p.locator('#peS3Http').isVisible()), `${lang}: not about https`);
  await p.locator('#peSave').click();
  check(await says('peError', t['s3.error.no_bucket']), `${lang}: asks for the bucket`);
  await p.locator('#peS3Bucket').fill('scans');
  await p.locator('#peSave').click();
  check(await says('peError', t['s3.error.no_key']), `${lang}: asks for the access key`);
  await p.locator('#peS3Key').fill('falsch');
  await p.locator('#peSave').click();
  check(await says('peError', t['s3.error.no_secret']), `${lang}: asks for the secret key`);

  await p.locator('#peS3Secret').fill('geheim');
  await p.locator('#peS3Folder').fill('Scans/Post');
  await p.locator('#peS3Check').click();
  check(await says('peS3CheckText', t['s3.error.key_refused']), `${lang}: the check says why not`);
  await p.locator('#peS3Key').fill('muster');
  await p.locator('#peS3Check').click();
  check(await says('peS3CheckText', t['webdav.check_ok']), `${lang}: the check says it works`);
  await box.scrollIntoViewIfNeeded();
  if (shots) await p.screenshot({ path: join(shots, `s3-editor-${lang}.png`) });

  await p.locator('#peSave').click();
  await p.waitForFunction(() => !ui.edit);
  const saved = (await calls('profile_save'))[0];
  check(saved.s3Secret === 'geheim' && !JSON.stringify(saved.profile).includes('geheim'), `${lang}: the secret key apart from the profile`);
  check(saved.profile.s3.folder === 'Scans/Post' && saved.profile.targets.length === 2 && saved.profile.destination === 'folder', `${lang}: stored with the folder`);

  // opened again: the secret key is only known to be there
  await edit();
  check(await p.waitForFunction((w) => document.getElementById('peS3Secret').placeholder === w, t['profiles.password_unchanged'], { timeout: 5000 })
    .then(() => true, () => false) && (await p.locator('#peS3Secret').inputValue()) === '', `${lang}: the secret key is not shown`);
  await p.locator('#peTargets').getByRole('button', { name: t['profiles.target_remove'] }).first().click();
  await p.locator('#peSave').click();
  await p.waitForFunction(() => !ui.edit);
  const only = (await calls('profile_save'))[1];
  check(only.s3Secret === null && JSON.stringify(only.profile.targets) === '[{"kind":"s3"}]' && only.profile.folder === 'D:\\Scans', `${lang}: S3 only, the folder kept for failures`);

  // the main window
  await p.evaluate(() => { ui.view = 'main'; render(); });
  check(await says('destHint', t['file.to_s3']), `${lang}: says where it goes`);
  await p.evaluate((note) => {
    ui.saved = { path: null, paths: [], copies: [], documents: 1, sent: false, uploaded: true, failed: false, missed: false, note, files: [], pages: 1, profile: '', print: false };
    render();
  }, t['s3.sent'].replace('{file}', 'Scans/Post/Brief.pdf'));
  check((await p.locator('#savedTitle').textContent()) === t['saved.webdav_title'], `${lang}: says it was uploaded`);
  check(errors.length === 0, `${lang}: no script errors ${errors.join('; ')}`);
  await context.close();
}

const browser = await chromium.launch();
for (const lang of ['de', 'en', 'fr', 'es', 'it']) await run(browser, lang);
await browser.close();
console.log(failed ? `${failed} checks failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
