'use strict';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);
// page images come from the app's own "page" protocol; WebView2 (Windows) reaches custom
// protocols as http://<name>.localhost, WebKitGTK (Linux) as <name>://localhost
const PAGE_BASE = navigator.userAgent.includes('Windows') ? 'http://page.localhost/' : 'page://localhost/';
const pageUrl = (id) => PAGE_BASE + id;

const PROFILES = [
  { name: 'Dokument', info: 'Farbe 300', dpi: 300, duplex: true, color: true },
  { name: 'Grau', info: 'Grau 300', dpi: 300, duplex: true, color: false },
  { name: 'Foto', info: 'Farbe 600', dpi: 600, duplex: true, color: true },
  { name: 'Einseitig', info: 'nur Vorderseite', dpi: 300, duplex: false, color: true },
];
const MODES = [
  { value: 'small_window', name: 'Kleines Fenster', info: 'Name prüfen, dann speichern' },
  { value: 'save_directly', name: 'Gleich speichern', info: 'Ohne Nachfrage in den Standardordner' },
  { value: 'main_window', name: 'Hauptfenster', info: 'Seiten erst ansehen und ordnen' },
];

const ui = {
  view: 'main',
  conn: { state: 'searching', text: 'sucht Scanner', scanning: false },
  settings: null,
  pages: [],          // { id, rot, blank, keep }: blank pages are left out unless kept
  sel: 0,             // index into pages
  undo: [],           // stack of { pages, sel }, newest last
  dropped: [],        // ids removed from the document, freed on save / next
  banner: '',
  saved: '',
  folder: '',         // target folder for the current document ('' = standard folder)
  nameTouched: false,
  busy: false,        // scan from this window running
  saving: false,      // save from this window running
  savingLong: false,  // …for a moment already: the button says so
  fixing: '',         // 'ssh' or 'profile' while that button's work runs
  fixError: '',
  setupStep: 1,
  restore: null,      // picked backup waiting for confirmation: { path, info }
  update: { current: '', version: null, notes: null }, // from update_known / update-available
  updateLater: '',    // version the user put off in this window
  updateNotes: false, // release notes shown
  updateBusy: false,  // downloading and installing
  updateProgress: null, // { done, total } of the download
  updateMsg: '',      // result of the last check or install attempt
};

// ---------- helpers ----------

function plural(n) { return n === 1 ? '1 Seite' : `${n} Seiten`; }

// Pages that are left out of the PDF: blank ones (unless kept) while the switch is on. When
// every page is blank, none is left out: then the scan had a reason.
function goneSet() {
  const gone = new Set();
  if (!ui.settings || !ui.settings.drop_blank) return gone;
  for (const p of ui.pages) if (p.blank && !p.keep) gone.add(p.id);
  if (gone.size === ui.pages.length) gone.clear();
  return gone;
}
function rot(r) { return ((r % 360) + 360) % 360; }
function errText(e) { return typeof e === 'string' ? e : (e && e.message) || String(e); }

async function refreshName(force) {
  if (force || !ui.nameTouched || !$('name').value.trim()) {
    $('name').value = await invoke('suggested_name');
    ui.nameTouched = false;
  }
}

// ---------- kept while the window is closed ----------

// Closing the window ends it (and its webview): Onyxscan keeps the document so that reopening
// shows the same pages, order, turns, name and folder. Off until the earlier document is back.
let docRestored = false;
let lastDoc = '';
function stashDoc() {
  if (!docRestored) return;
  const doc = JSON.stringify({
    pages: ui.pages, sel: ui.sel, dropped: ui.dropped, folder: ui.folder,
    name: $('name').value, nameTouched: ui.nameTouched,
  });
  if (doc === lastDoc) return;
  lastDoc = doc;
  invoke('main_stash', { doc: JSON.parse(doc) }).catch(() => {});
}

function restoreDoc(doc) {
  if (doc && Array.isArray(doc.pages)) {
    ui.pages = doc.pages;
    ui.sel = Math.max(0, Math.min(doc.sel || 0, ui.pages.length - 1));
    ui.dropped = doc.dropped || [];
    ui.folder = doc.folder || '';
    ui.nameTouched = !!doc.nameTouched;
    if (ui.pages.length && doc.name) $('name').value = doc.name;
  }
  docRestored = true;
}

// ---------- rendering ----------

function renderStatus() {
  const c = ui.conn;
  const scanning = c.scanning || ui.busy;
  const SHORT = {
    connected: 'bereit', searching: 'sucht', not_paired: 'nicht eingerichtet',
    not_selected: 'Onyxscan nicht gewählt', busy: 'belegt', not_found: 'nicht gefunden', failed: 'Fehler',
    profile_missing: 'Profil fehlt',
  };
  $('statusText').textContent = scanning ? 'scannt'
    : c.saving ? (ui.settings && ui.settings.ocr ? 'erkennt Text' : 'speichert')
    : SHORT[c.state] || c.text;
  $('statusText').title = c.text;
  $('dot').style.background = scanning || c.saving ? 'var(--accent)'
    : c.state === 'connected' ? 'var(--ok)'
    : c.state === 'searching' ? '#52525b' : 'var(--bad)';
}

function renderProfiles() {
  const box = $('profiles');
  box.replaceChildren();
  const s = ui.settings;
  for (const p of PROFILES) {
    const b = document.createElement('button');
    b.type = 'button';
    const on = s && s.dpi === p.dpi && s.duplex === p.duplex && s.color === p.color;
    b.className = 'prof' + (on ? ' on' : '');
    b.setAttribute('aria-pressed', b.classList.contains('on'));
    b.innerHTML = '<b></b><small></small>';
    b.querySelector('b').textContent = p.name;
    b.querySelector('small').textContent = p.info;
    b.onclick = () => saveSettings({ dpi: p.dpi, duplex: p.duplex, color: p.color });
    box.append(b);
  }
}

function renderStrip(gone) {
  const strip = $('strip');
  strip.replaceChildren();
  let n = 0;
  ui.pages.forEach((p, i) => {
    const out = gone.has(p.id);
    if (!out) n++;
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'thumb' + (i === ui.sel ? ' on' : '') + (out ? ' gone' : '');
    b.draggable = true;
    b.setAttribute('aria-label', out ? 'Leere Seite anzeigen, fällt weg' : `Seite ${n} anzeigen`);
    const paper = document.createElement('span');
    paper.className = 'paper';
    const img = document.createElement('img');
    img.src = pageUrl(p.id);
    img.alt = '';
    img.draggable = false;
    const r = rot(p.rot);
    img.style.transform = `rotate(${r}deg)` + (r % 180 ? ' scale(.7)' : '');
    paper.append(img);
    const label = document.createElement('span');
    // numbers as in the PDF; a left-out page has none
    label.textContent = out ? 'fällt weg' : String(n);
    b.append(paper, label);
    b.onclick = () => { ui.sel = i; render(); };
    b.ondragstart = (e) => { e.dataTransfer.setData('text/plain', String(i)); };
    b.ondragover = (e) => { e.preventDefault(); b.classList.add('drop'); };
    b.ondragleave = () => b.classList.remove('drop');
    b.ondrop = (e) => {
      e.preventDefault();
      const from = Number(e.dataTransfer.getData('text/plain'));
      if (Number.isInteger(from) && from !== i) movePage(from, i);
    };
    strip.append(b);
  });
}

function fitBig() {
  const img = $('bigImg');
  const p = ui.pages[ui.sel];
  if (!p || !img.naturalWidth) return;
  const r = rot(p.rot);
  let scale = 1;
  if (r % 180) {
    const fw = $('frame').clientWidth, fh = $('frame').clientHeight;
    const w = img.clientWidth, h = img.clientHeight;
    // turned sideways, the image's box is h × w: fit that into the frame
    scale = Math.min(fw / h, fh / w);
  }
  // unnormalised angle: each click turns on clockwise instead of spinning back at 360
  img.style.transform = `rotate(${p.rot}deg) scale(${scale})`;
}

function render() {
  stashDoc();
  renderStatus();
  const c = ui.conn;
  const scanning = c.scanning || ui.busy;
  const has = ui.pages.length > 0;
  const gone = goneSet();
  const kept = ui.pages.length - gone.size;

  for (const v of ['viewMain', 'viewSettings', 'viewSetup']) $(v).hidden = true;
  $({ main: 'viewMain', settings: 'viewSettings', setup: 'viewSetup' }[ui.view]).hidden = false;
  $('toSettings').hidden = ui.view !== 'main';

  // centre area: exactly one of these
  const offline = !scanning && !has && !ui.saved && c.state !== 'connected';
  $('msgOffline').hidden = !offline;
  if (offline) {
    // ScanSnap Home holding the scanner and a missing profile can be fixed from here; another
    // user selected on the panel (not_selected) only at the scanner
    const ssh = c.state === 'busy' && c.scansnap_home;
    const prof = c.state === 'profile_missing';
    $('offlineTitle').textContent = c.state === 'searching' ? 'Sucht Scanner …'
      : c.state === 'not_selected' ? 'Onyxscan ist nicht gewählt'
      : c.state === 'busy' ? 'Scanner ist belegt'
      : prof ? 'Profil fehlt am Scanner' : 'Scanner nicht gefunden';
    $('offlineText').textContent = c.state === 'searching' ? ''
      : ssh ? 'ScanSnap Home hält den Scanner. Onyxscan kann es beenden; nach dem nächsten Anmelden startet es wieder.'
      : prof ? 'Onyxscan ist am Display gewählt, hat dort aber kein Profil. Beim Scannen meldet das Display „Das Gerät antwortet nicht“.'
      : c.text;
    $('endSsh').hidden = !ssh && ui.fixing !== 'ssh';
    $('endSsh').disabled = !!ui.fixing;
    $('endSsh').textContent = ui.fixing === 'ssh' ? 'Beendet ScanSnap Home …' : 'ScanSnap Home beenden';
    $('rewriteProfile').hidden = !prof && ui.fixing !== 'profile';
    $('rewriteProfile').disabled = !!ui.fixing;
    $('rewriteProfile').textContent = ui.fixing === 'profile' ? 'Schreibt Profil …' : 'Profil neu schreiben';
    $('retry').hidden = c.state === 'searching';
    $('retry').disabled = !!ui.fixing;
    $('offlineError').hidden = !ui.fixError;
    $('offlineError').textContent = ui.fixError;
  }
  $('scanning').hidden = !(scanning && !has);
  $('preview').hidden = !has;
  $('msgSaved').hidden = !(ui.saved && !has && !scanning);
  $('savedPath').textContent = ui.saved;
  $('msgEmpty').hidden = !(!offline && !scanning && !has && !ui.saved);
  renderUpdate();
  $('banner').hidden = !ui.banner;
  $('bannerText').textContent = ui.banner;

  if (has) {
    ui.sel = Math.min(Math.max(ui.sel, 0), ui.pages.length - 1);
    const p = ui.pages[ui.sel];
    const img = $('bigImg');
    if (img.dataset.id !== String(p.id)) {
      img.dataset.id = String(p.id);
      img.style.transform = '';
      img.src = pageUrl(p.id);
    }
    img.classList.toggle('gone', gone.has(p.id));
    fitBig();
    // a blank page: keep it after all, or leave it out again; the space stays reserved so the
    // row does not shift under the mouse
    const canKeep = p.blank && ui.settings && ui.settings.drop_blank && (gone.has(p.id) || p.keep);
    $('keepBlank').style.visibility = canKeep ? 'visible' : 'hidden';
    $('keepBlank').disabled = !canKeep;
    $('keepBlank').textContent = p.keep ? 'Weglassen' : 'Doch behalten';
    $('mvLeft').disabled = ui.sel === 0;
    $('mvRight').disabled = ui.sel === ui.pages.length - 1;
  }
  // keep the space reserved: a button appearing would shift the row under the mouse
  $('undo').style.visibility = ui.undo.length ? 'visible' : 'hidden';
  $('undo').disabled = !ui.undo.length;

  $('strip').hidden = !has;
  if (has) renderStrip(gone);
  renderProfiles();

  const scanBtn = $('scanBtn');
  scanBtn.textContent = scanning ? 'Scannt …' : has ? 'Anfügen' : 'Scannen';
  scanBtn.disabled = scanning || c.state === 'not_paired';

  renderFolders();
  $('mainCrop').checked = !!(ui.settings && ui.settings.crop);
  $('summary').textContent = !has ? 'Noch nichts zu speichern'
    : plural(kept) + (gone.size ? `, ${gone.size} leer weggelassen` : '');
  $('dropBlank').checked = !!(ui.settings && ui.settings.drop_blank);
  $('saveBtn').disabled = !kept || scanning || ui.saving || !$('name').value.trim();
  $('saveBtn').textContent = ui.savingLong ? (ui.settings.ocr ? 'Erkennt Text …' : 'Speichert …') : 'Als PDF speichern';
  $('ocrMain').checked = !!(ui.settings && ui.settings.ocr);
  $('ocrMain').disabled = ui.saving;
}

// ---------- target folder ----------

const OTHER_FOLDER = '(anderer Ordner)';

/// The folder the next PDF goes to: the one picked for this document, else the standard folder.
function targetFolder() {
  return ui.folder || (ui.settings ? ui.settings.folder : '');
}

/// Fills the folder choice: standard folder, the last used ones, the one picked for this document,
/// and "Anderer Ordner …".
function renderFolders() {
  const sel = $('folder');
  if (!ui.settings || document.activeElement === sel) return;
  const list = [ui.settings.folder, ...(ui.settings.recent_folders || [])];
  if (ui.folder) list.unshift(ui.folder);
  const seen = new Set();
  sel.replaceChildren();
  for (const f of list) {
    if (!f || seen.has(f.toLowerCase())) continue;
    seen.add(f.toLowerCase());
    const o = document.createElement('option');
    o.value = f;
    // folder name first: long paths would only show their beginning
    const sep = f.includes('\\') ? '\\' : '/';
    const parts = f.split(/[\\/]/).filter(Boolean);
    const name = parts.pop() || f;
    const where = (f.startsWith('/') ? '/' : '') + parts.join(sep);
    o.textContent = (f === ui.settings.folder ? `${name} (Standard)` : name) + (where ? `  —  ${where}` : '');
    o.title = f;
    sel.append(o);
  }
  const other = document.createElement('option');
  other.value = OTHER_FOLDER;
  other.textContent = 'Anderer Ordner …';
  sel.append(other);
  sel.value = targetFolder();
  sel.title = targetFolder();
}

// ---------- page editing ----------

function remember() {
  ui.undo.push({ pages: ui.pages.map((p) => ({ ...p })), sel: ui.sel });
  if (ui.undo.length > 50) ui.undo.shift();
}

function movePage(from, to) {
  remember();
  const [p] = ui.pages.splice(from, 1);
  ui.pages.splice(to, 0, p);
  ui.sel = to;
  render();
}

function addPages(result) {
  const wasEmpty = ui.pages.length === 0;
  if (result.pages && result.pages.length) {
    if (wasEmpty) ui.saved = '';
    // the scan suggests a turn when the text lies upside down or sideways
    for (const p of result.pages) ui.pages.push({ id: p.id, rot: p.rotate || 0, blank: !!p.blank, keep: false });
    if (wasEmpty) { ui.sel = 0; ui.undo = []; refreshName(false).then(render); }
  }
  ui.banner = result.error || '';
  render();
}

async function doScan() {
  if (ui.busy || ui.conn.scanning) return;
  ui.busy = true;
  ui.banner = '';
  render();
  try {
    addPages(await invoke('scan'));
  } catch (e) {
    ui.banner = errText(e);
  } finally {
    ui.busy = false;
    render();
  }
}

async function save() {
  const name = $('name').value.trim();
  const gone = goneSet();
  const kept = ui.pages.filter((p) => !gone.has(p.id));
  if (!kept.length || !name || ui.saving) return;
  ui.saving = true;
  $('saveError').hidden = true;
  render();
  // reading the text takes a moment per page: say so, but not for quick saves
  const slow = setTimeout(() => { ui.savingLong = true; render(); }, 300);
  try {
    const path = await invoke('save_pdf', {
      order: kept.map((p) => [p.id, rot(p.rot)]),
      name,
      folder: targetFolder(),
    });
    await invoke('discard', { ids: ui.pages.map((p) => p.id).concat(ui.dropped) });
    ui.pages = []; ui.dropped = []; ui.undo = []; ui.banner = '';
    ui.saved = path;
    ui.savedFolder = targetFolder();
    ui.folder = '';
    ui.settings = await invoke('settings_get');
    await refreshName(true);
  } catch (e) {
    // pages stay; saving can be retried (e.g. NAS back, other folder)
    $('saveError').textContent = errText(e);
    $('saveError').hidden = false;
  } finally {
    clearTimeout(slow);
    ui.saving = false;
    ui.savingLong = false;
  }
  render();
}

// ---------- settings ----------

async function saveSettings(patch) {
  const next = { ...ui.settings, ...patch };
  try {
    await invoke('settings_set', { settings: next });
    ui.settings = next;
    note('Gespeichert');
  } catch (e) {
    note(errText(e), true);
  }
  render();
  renderSettings();
}

function note(text, bad) {
  const n = $('settingsNote');
  n.textContent = text;
  n.classList.toggle('err', !!bad);
  clearTimeout(note.t);
  if (!bad) note.t = setTimeout(() => { n.textContent = ''; }, 2500);
}

function example(pattern) {
  const d = new Date();
  const pad = (x) => String(x).padStart(2, '0');
  return (pattern || '')
    .replaceAll('{datum}', `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`)
    .replaceAll('{zeit}', `${pad(d.getHours())}-${pad(d.getMinutes())}`)
    .replaceAll('{nr}', '1') + '.pdf';
}

function updateBusyText(u) {
  const p = ui.updateProgress;
  if (p && p.total && p.done >= p.total) return `Onyxscan ${u.version} wird installiert und startet gleich neu …`;
  if (p && p.total) return `Lädt Onyxscan ${u.version} … ${Math.floor((p.done / p.total) * 100)} %`;
  return `Lädt Onyxscan ${u.version} …`;
}

function renderUpdate() {
  const u = ui.update;
  const updated = !!u.updated_from;
  const show = updated || (!!u.version && ui.updateLater !== u.version);
  $('updateBar').hidden = !show;
  if (show && updated) {
    // first start after an update: say so once
    $('updateText').textContent = `Onyxscan wurde von Version ${u.updated_from} auf ${u.current} aktualisiert.`;
    $('updateNotesBtn').hidden = true;
    $('updateNotes').hidden = true;
    $('updateInstall').hidden = true;
    $('updateLater').hidden = false;
    $('updateLater').textContent = 'OK';
  } else if (show) {
    $('updateText').textContent = ui.updateBusy
      ? updateBusyText(u)
      : (ui.updateMsg && ui.view === 'main' ? ui.updateMsg : `Onyxscan ${u.version} ist da.`);
    $('updateNotesBtn').hidden = !u.notes || ui.updateBusy;
    $('updateNotes').hidden = !ui.updateNotes || !u.notes;
    $('updateNotes').textContent = u.notes || '';
    $('updateInstall').hidden = false;
    $('updateInstall').disabled = ui.updateBusy;
    $('updateLater').hidden = ui.updateBusy;
    $('updateLater').textContent = 'Später';
  }
  $('updateVersion').textContent = u.current ? `Installiert: Version ${u.current}` : '';
  $('updateState').textContent = ui.updateMsg;
}

async function updateCheckNow() {
  ui.updateMsg = 'Sucht …';
  render();
  try {
    ui.update = await invoke('update_check');
    ui.updateLater = '';
    ui.updateMsg = ui.update.version ? `Version ${ui.update.version} ist da.` : 'Onyxscan ist auf dem neuesten Stand.';
  } catch (e) {
    ui.updateMsg = errText(e);
  }
  render();
}

async function updateInstall() {
  if (ui.updateBusy) return;
  ui.updateBusy = true;
  ui.updateMsg = '';
  ui.updateProgress = null;
  render();
  try {
    await invoke('update_install'); // ends the app and starts the new version
  } catch (e) {
    ui.updateMsg = errText(e);
  } finally {
    ui.updateBusy = false;
    render();
  }
}

function renderSettings() {
  const s = ui.settings;
  if (!s) return;
  $('updateCheck').checked = s.update_check;
  $('setFolder').textContent = s.folder;
  $('setFolder').title = s.folder;
  if (document.activeElement !== $('pattern')) $('pattern').value = s.name_pattern;
  $('patternExample').textContent = 'Ergibt: ' + example($('pattern').value);
  $('autostart').checked = s.autostart;
  $('crop').checked = s.crop;
  $('autoRotate').checked = s.auto_rotate;
  $('setDropBlank').checked = s.drop_blank;
  $('ocr').checked = s.ocr;
  const box = $('modes');
  box.replaceChildren();
  for (const m of MODES) {
    const l = document.createElement('label');
    l.className = 'choice' + (s.after_button === m.value ? ' on' : '');
    l.innerHTML = '<input type="radio" name="taste"><span><strong></strong><small></small></span>';
    const input = l.querySelector('input');
    input.checked = s.after_button === m.value;
    input.onchange = () => saveSettings({ after_button: m.value });
    l.querySelector('strong').textContent = m.name;
    l.querySelector('small').textContent = m.info;
    box.append(l);
  }
}

async function openSettings() {
  ui.view = 'settings';
  $('ip').value = await invoke('scanner_ip');
  $('testText').textContent = '';
  renderSettings();
  render();
}

// ---------- setup ----------

function setupStep(step, text, error) {
  ui.setupStep = step;
  for (let i = 1; i <= 3; i++) $('st' + i).classList.toggle('on', i <= step);
  $('setupTitle').textContent = step === 3 ? 'Fertig' : 'Einrichten';
  $('setupText').textContent = text;
  $('setupPair').hidden = step !== 1;
  $('setupImport').hidden = step !== 1;
  $('setupDone').hidden = step !== 3;
  $('setupError').hidden = !error;
  $('setupError').textContent = error || '';
}

const SETUP_START = 'Onyxscan meldet sich beim iX1600 als eigener Benutzer an. Was am Scanner schon eingerichtet ist, bleibt erhalten; vorher wird eine Sicherung angelegt.';
const SETUP_SELECT = 'Jetzt am Display des Scanners oben auf den Benutzernamen tippen und „Onyxscan“ wählen. Onyxscan wartet darauf.';

async function setupPair() {
  setupStep(2, 'Koppelt mit dem Scanner …');
  $('setupPair').disabled = true;
  try {
    const r = await invoke('pair');
    if (r.profile_written) setupStep(3, 'Onyxscan ist eingerichtet. Papier einlegen und die Scan-Taste drücken.');
    else setupStep(2, SETUP_SELECT);
  } catch (e) {
    setupStep(1, SETUP_START, errText(e));
  } finally {
    $('setupPair').disabled = false;
  }
}

// ---------- backup ----------

// file dialogs cannot be clicked headless: the test driver sets a path (only fake builds use it)
const testPath = () => window.__onyxTestPath || null;

const ID_PLAN = {
  take: 'wird übernommen, kein neues Koppeln nötig',
  same: 'ist schon dieselbe',
  kept: 'bleibt: dieser PC ist schon mit dem Scanner gekoppelt',
  none: 'nicht in der Datei',
};

function settingsSummary(s) {
  return [s.folder, example(s.name_pattern), `${s.color === false ? 'Grau' : 'Farbe'} ${s.dpi} dpi, ${s.duplex ? 'beidseitig' : 'nur Vorderseite'}`].join('\n');
}

async function backupSave() {
  try {
    const p = await invoke('backup_save', { path: testPath() });
    if (p) note('Gesichert: ' + p);
  } catch (e) { note(errText(e), true); }
}

// where the import was started: 'setup' or 'settings'
function restoreError(text) {
  if (ui.view === 'setup') setupStep(1, SETUP_START, text);
  else note(text, true);
}

async function backupLoad() {
  let pick;
  try {
    pick = await invoke('backup_pick', { path: testPath() });
  } catch (e) { restoreError(errText(e)); return; }
  if (!pick) return;
  const info = pick.info;
  if (info.kind === 'kennung') {
    // an older identity file: nothing to replace, take it at once
    await backupImport(pick.path, false);
    return;
  }
  if (info.identity !== 'take' && !info.settings_differ) {
    restoreError(info.identity === 'kept'
      ? 'Nichts zu übernehmen: die Einstellungen sind gleich, und dieser PC hat schon eine eigene Kennung'
      : 'Nichts zu übernehmen: alles ist schon so');
    return;
  }
  ui.restore = pick;
  $('rsId').textContent = ID_PLAN[info.identity];
  const s = info.settings;
  $('rsSetLabel').hidden = $('rsSet').hidden = !s;
  $('rsSet').textContent = s ? (info.settings_differ ? settingsSummary(s) : 'gleich wie jetzt') : '';
  $('rsReplaceRow').hidden = !(s && info.settings_differ);
  $('rsReplace').checked = true;
  $('rsHint').hidden = !(s && info.settings_differ && info.folder_missing);
  $('rsHint').textContent = 'Den Ordner gibt es auf diesem PC noch nicht; er wird beim ersten Speichern angelegt.';
  $('rsError').hidden = true;
  $('restore').hidden = false;
  $('rsOk').focus();
}

function closeRestore() {
  ui.restore = null;
  $('restore').hidden = true;
}

async function backupImport(path, replace) {
  let done;
  try {
    done = await invoke('backup_import', { path, replaceSettings: replace });
  } catch (e) {
    if (!$('restore').hidden) { $('rsError').textContent = errText(e); $('rsError').hidden = false; }
    else restoreError(errText(e));
    return;
  }
  closeRestore();
  ui.settings = await invoke('settings_get');
  const parts = [];
  if (done.identity === 'take') parts.push('Kennung übernommen');
  if (done.identity === 'kept') parts.push('Kennung dieses PCs bleibt');
  if (done.settings_replaced) parts.push('Einstellungen übernommen');
  const text = parts.join(', ') || 'Nichts geändert';
  if (ui.view === 'setup') {
    if (done.identity === 'take') setupStep(2, text + '. Verbindet …');
    else setupStep(1, text + '.');
  } else {
    $('ip').value = await invoke('scanner_ip');
    renderSettings();
    note(text);
  }
  await refreshName(false);
  render();
}

// called on every state change while the setup is open
async function setupOnState() {
  if (ui.view !== 'setup' || ui.setupStep !== 2) return;
  const s = ui.conn.state;
  if (s === 'not_selected') setupStep(2, SETUP_SELECT);
  if ((s === 'connected' || s === 'profile_missing') && !setupOnState.running) {
    // selected now (still without a profile): pair once more so the Onyxscan profile is
    // written for this user
    setupOnState.running = true;
    try {
      const r = await invoke('pair');
      if (r.profile_written) setupStep(3, 'Onyxscan ist eingerichtet. Papier einlegen und die Scan-Taste drücken.');
    } catch (e) {
      setupStep(2, SETUP_SELECT, errText(e));
    } finally {
      setupOnState.running = false;
    }
  }
}

// ---------- fixing from the offline message ----------

// runs `work` (returns the new state) with its button showing progress
async function fix(kind, work) {
  if (ui.fixing) return;
  ui.fixing = kind;
  ui.fixError = '';
  render();
  try {
    ui.conn = await work();
  } catch (e) {
    ui.fixError = errText(e);
  } finally {
    ui.fixing = '';
    render();
  }
}

function endScanSnapHome() {
  return fix('ssh', () => invoke('end_scansnap_home'));
}

function rewriteProfile() {
  return fix('profile', async () => {
    // pairing backs up the scanner's list first, then writes the profile for the selected user
    const r = await invoke('pair');
    if (!r.profile_written) throw new Error('Profil nicht geschrieben: am Display ist ein anderer Benutzer gewählt');
    return invoke('test_connection');
  });
}

// ---------- wiring ----------

function wire() {
  $('scanBtn').onclick = doScan;
  $('bannerAgain').onclick = () => { ui.banner = ''; doScan(); };
  $('bannerClose').onclick = () => { ui.banner = ''; render(); };
  $('updateNotesBtn').onclick = () => { ui.updateNotes = !ui.updateNotes; render(); };
  $('updateInstall').onclick = updateInstall;
  $('updateLater').onclick = () => {
    if (ui.update.updated_from) {
      ui.update.updated_from = null;
      invoke('update_seen').catch(() => {});
    } else {
      ui.updateLater = ui.update.version;
      ui.updateMsg = '';
    }
    render();
  };
  $('updateNow').onclick = updateCheckNow;
  $('updateCheck').onchange = () => saveSettings({ update_check: $('updateCheck').checked });
  $('retry').onclick = async () => {
    ui.conn = { ...ui.conn, state: 'searching', text: 'sucht Scanner' };
    render();
    ui.conn = await invoke('test_connection');
    render();
  };
  $('endSsh').onclick = endScanSnapHome;
  $('rewriteProfile').onclick = rewriteProfile;
  $('mvLeft').onclick = () => { if (ui.sel > 0) movePage(ui.sel, ui.sel - 1); };
  $('mvRight').onclick = () => { if (ui.sel < ui.pages.length - 1) movePage(ui.sel, ui.sel + 1); };
  $('rotate').onclick = () => {
    const p = ui.pages[ui.sel];
    if (!p) return;
    remember();
    p.rot += 90;
    render();
  };
  $('remove').onclick = () => {
    const p = ui.pages[ui.sel];
    if (!p) return;
    remember();
    ui.pages.splice(ui.sel, 1);
    ui.dropped.push(p.id);
    render();
  };
  $('keepBlank').onclick = () => {
    const p = ui.pages[ui.sel];
    if (!p || !p.blank) return;
    remember();
    p.keep = !p.keep;
    render();
  };
  $('dropBlank').onchange = () => saveSettings({ drop_blank: $('dropBlank').checked });
  $('undo').onclick = () => {
    const last = ui.undo.pop();
    if (!last) return;
    ui.pages = last.pages;
    ui.sel = last.sel;
    render();
  };
  $('bigImg').onload = fitBig;
  window.addEventListener('resize', fitBig);
  $('name').oninput = () => { ui.nameTouched = true; render(); };
  $('name').onkeydown = (e) => { if (e.key === 'Enter') save(); };
  $('saveBtn').onclick = save;
  $('setFolderBtn').onclick = async () => {
    const f = await invoke('pick_folder');
    if (f) await saveSettings({ folder: f });
  };
  $('folder').onchange = async () => {
    const v = $('folder').value;
    if (v === OTHER_FOLDER) {
      const f = await invoke('pick_folder');
      if (f) ui.folder = f;
    } else {
      ui.folder = v;
    }
    render();
  };
  $('mainCrop').onchange = () => saveSettings({ crop: $('mainCrop').checked });
  $('openPdf').onclick = () => invoke('open_file', { path: ui.saved });
  $('openDir').onclick = () => invoke('open_folder', { path: ui.savedFolder || ui.settings.folder });
  $('nextDoc').onclick = () => { ui.saved = ''; render(); };

  document.addEventListener('keydown', (e) => {
    if (ui.view !== 'main' || e.target.tagName === 'INPUT' || !ui.pages.length) return;
    if (e.key === 'ArrowLeft' && ui.sel > 0) { ui.sel--; render(); }
    else if (e.key === 'ArrowRight' && ui.sel < ui.pages.length - 1) { ui.sel++; render(); }
    else if (e.key === 'Delete') $('remove').onclick();
    else if (e.key === 'r' || e.key === 'R') $('rotate').onclick();
    else if (e.key === 'z' && e.ctrlKey) $('undo').onclick();
  });

  // settings
  $('toSettings').onclick = openSettings;
  $('back').onclick = () => { ui.view = 'main'; render(); };
  $('pattern').oninput = () => { $('patternExample').textContent = 'Ergibt: ' + example($('pattern').value); };
  $('pattern').onchange = () => saveSettings({ name_pattern: $('pattern').value.trim() || '{datum} Scan {nr}' }).then(() => refreshName(false));
  $('autostart').onchange = () => saveSettings({ autostart: $('autostart').checked });
  $('crop').onchange = () => saveSettings({ crop: $('crop').checked });
  $('autoRotate').onchange = () => saveSettings({ auto_rotate: $('autoRotate').checked });
  $('setDropBlank').onchange = () => saveSettings({ drop_blank: $('setDropBlank').checked });
  $('ocr').onchange = () => saveSettings({ ocr: $('ocr').checked });
  $('ocrMain').onchange = () => saveSettings({ ocr: $('ocrMain').checked });
  $('ip').onchange = async () => {
    try { await invoke('set_scanner_ip', { ip: $('ip').value }); note('Gespeichert'); }
    catch (e) { note(errText(e), true); }
  };
  $('testConn').onclick = async () => {
    $('testText').textContent = 'Verbindet …';
    try {
      await invoke('set_scanner_ip', { ip: $('ip').value });
      ui.conn = await invoke('test_connection');
      $('testText').textContent = ui.conn.state === 'connected' ? 'Verbunden' : ui.conn.text;
      $('ip').value = await invoke('scanner_ip');
    } catch (e) { $('testText').textContent = errText(e); }
    render();
  };
  $('searchBtn').onclick = async () => {
    $('testText').textContent = 'Sucht …';
    const found = await invoke('search');
    if (found.length) { $('ip').value = found[0]; $('testText').textContent = 'Gefunden: ' + found.join(', '); }
    else $('testText').textContent = 'Kein Scanner gefunden';
  };
  $('backupSave').onclick = backupSave;
  $('backupLoad').onclick = backupLoad;
  $('rsOk').onclick = () => { if (ui.restore) backupImport(ui.restore.path, $('rsReplace').checked && !$('rsReplaceRow').hidden); };
  $('rsCancel').onclick = closeRestore;
  $('restore').onkeydown = (e) => { if (e.key === 'Escape') closeRestore(); };
  $('repair').onclick = () => { ui.view = 'setup'; setupStep(1, SETUP_START); render(); };

  // setup
  $('setupPair').onclick = setupPair;
  $('setupImport').onclick = backupLoad;
  $('setupDone').onclick = () => { ui.view = 'main'; render(); };
}

async function start() {
  wire();
  ui.settings = await invoke('settings_get');
  ui.conn = await invoke('status');
  if (!(await invoke('has_identity'))) {
    ui.view = 'setup';
    setupStep(1, SETUP_START);
  }
  await refreshName(true);
  restoreDoc(await invoke('main_restore'));
  ui.update = await invoke('update_known');
  render();

  await listen('scanner-state', (e) => {
    ui.conn = e.payload;
    if (ui.conn.state === 'connected') ui.fixError = '';
    if (ui.conn.state === 'not_paired' && ui.view === 'main') { ui.view = 'setup'; setupStep(1, SETUP_START); }
    render();
    setupOnState();
  });
  await listen('pages-added', (e) => { if (ui.view !== 'main') ui.view = 'main'; addPages(e.payload); });
  await listen('start-scan', () => { ui.view = 'main'; doScan(); });
  await listen('update-available', (e) => { ui.update = e.payload; render(); });
  await listen('update-progress', (e) => { ui.updateProgress = e.payload; render(); });
  // listening now: scans that came while the window was closed, a scan asked for from the tray
  const waiting = await invoke('main_ready');
  for (const r of waiting.pages) { if (ui.view !== 'main') ui.view = 'main'; addPages(r); }
  if (waiting.start_scan) { ui.view = 'main'; doScan(); }
}

start();
