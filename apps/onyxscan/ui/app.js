'use strict';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);
// page images come from the app's own "page" protocol; WebView2 (Windows) reaches custom
// protocols as http://<name>.localhost, WebKitGTK (Linux) as <name>://localhost
const PAGE_BASE = navigator.userAgent.includes('Windows') ? 'http://page.localhost/' : 'page://localhost/';
const pageUrl = (id) => PAGE_BASE + id;

// built when drawn: the texts follow the language
const modes = () => [
  { value: 'small_window', name: T('mode.small_window'), info: T('mode.small_window_info') },
  { value: 'save_directly', name: T('mode.save_directly'), info: T('mode.save_directly_info') },
  { value: 'main_window', name: T('mode.main_window'), info: T('mode.main_window_info') },
];
// works in both languages ({datum} and {date} mean the same)
const DEFAULT_PATTERN = '{datum} Scan {nr}';

const ui = {
  view: 'main',
  conn: { state: 'searching', text: '', scanning: false },
  settings: null,
  pages: [],          // { id, rot, blank, keep }: blank pages are left out unless kept
  sel: 0,             // index into pages
  undo: [],           // stack of { pages, sel }, newest last
  dropped: [],        // ids removed from the document, freed on save / next
  banner: '',
  saved: null,        // what the last save did: { path, sent, failed, note }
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
  edit: null,         // profile in the editor (a copy; id '' for a new one)
  editIconOther: false, // the editor's panel icon is a number of its own, not a named one
  editHasPw: false,   // a PDF password is stored for the profile in the editor
  editHasToken: false, // a Paperless token is stored for the profile in the editor
  imported: null,     // profiles found in ScanSnap Home, waiting for a choice
  parts: { key: '', sizes: [] }, // page counts of the documents saving makes (split scans)
  recent: [],         // recently saved documents (newest first), as recent_list gives them
  recentEdit: null,   // { id, kind: 'rename' | 'move', value } while a row is being changed
  recentError: null,  // { id, text }: what went wrong in that row
  recentBusy: false,  // a rename or move runs
  recentFocus: false, // the edit box was just opened: focus it
  autoDocs: { key: '', docs: [] }, // the automatic profile's documents (see auto_docs)
  choices: {},        // profile chosen by hand per document of the automatic profile, by first page
};

// ---------- helpers ----------

function plural(n) { return n === 1 ? T('pages.one') : T('pages.many', { n }); }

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

// The active profile (its values are mirrored in the settings' scan values).
function activeProfile() {
  const s = ui.settings;
  return s && (s.profiles || []).find((p) => p.id === s.profile);
}
const isJpeg = () => { const p = activeProfile(); return !!p && p.format === 'jpeg'; };
const isAutomatic = () => { const p = activeProfile(); return !!p && !!p.automatic; };

// A profile's colour mode in words.
function colorName(mode) {
  if (mode === 'gray') return T('common.gray');
  if (mode === 'auto') return T('common.auto_color');
  if (mode === 'black_white') return T('common.black_white');
  return T('common.color');
}

// The short line under a profile's name: colour and resolution, then what is special.
function profileInfo(p) {
  if (p.automatic) return T('profiles.info_automatic');
  const parts = [T('profiles.info', { color: colorName(p.color), dpi: p.dpi })];
  if (!p.duplex) parts.push(T('profiles.info_front'));
  if (p.format === 'jpeg') parts.push(T('profiles.info_jpeg'));
  else if (p.pdf_protection === 'password') parts.push(T('profiles.info_password'));
  if (sendsToPaperless(p)) parts.push(p.destination === 'both' ? T('profiles.info_both') : T('profiles.info_paperless'));
  return parts.join(' \u00b7 ');
}
// PDFs only: JPEGs always go into the folder
function sendsToPaperless(p) {
  return !!p && p.format !== 'jpeg' && (p.destination === 'paperless' || p.destination === 'both');
}
function errText(e) { return typeof e === 'string' ? e : (e && e.message) || String(e); }

async function refreshName(force) {
  if (force || !ui.nameTouched || !$('name').value.trim()) {
    // the pages in their order: the name may take text from the scan's first page
    $('name').value = await invoke('suggested_name', { pages: ui.pages.map((p) => p.id) });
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

// After the last sheet of a scan: how many pages are cut, checked and turned ({done, total}).
function preparing(c) {
  const p = c.scanning && c.progress;
  return p && p.stage === 'preparing' ? { done: p.done, total: p.total } : null;
}

function renderStatus() {
  const c = ui.conn;
  const scanning = c.scanning || ui.busy;
  const SHORT = {
    connected: T('status_short.connected'), searching: T('status_short.searching'),
    not_paired: T('status_short.not_paired'), not_selected: T('status_short.not_selected'),
    busy: T('status_short.busy'), not_found: T('status_short.not_found'), failed: T('status_short.failed'),
    profile_missing: T('status_short.profile_missing'),
  };
  const prep = preparing(c);
  $('statusText').textContent = prep ? T('status.preparing', prep)
    : scanning ? T('status.scanning')
    : c.saving ? (ui.settings && ui.settings.ocr ? T('status_short.reading_text') : T('status_short.saving'))
    : SHORT[c.state] || c.text;
  $('statusText').title = c.text;
  $('dot').style.background = scanning || c.saving ? 'var(--accent)'
    : c.state === 'connected' ? 'var(--ok)'
    : c.state === 'searching' ? '#52525b' : 'var(--bad)';
}

let drawnProfiles = '';
function renderProfiles() {
  const box = $('profiles');
  const s = ui.settings;
  const list = (s && s.profiles) || [];
  // redrawn only when something changed: keeps the scroll position and the focus
  const key = JSON.stringify([s && s.profile, list.map((p) => [p.id, p.name, profileInfo(p)]), I18N.lang]);
  if (key === drawnProfiles) return;
  drawnProfiles = key;
  box.replaceChildren();
  for (const p of list) {
    const b = document.createElement('button');
    b.type = 'button';
    const on = p.id === s.profile;
    b.className = 'prof' + (on ? ' on' : '');
    b.setAttribute('aria-pressed', String(on));
    b.innerHTML = '<b></b><small></small>';
    b.querySelector('b').textContent = p.name;
    b.querySelector('small').textContent = profileInfo(p);
    b.onclick = () => selectProfile(p.id);
    box.append(b);
    if (on) requestAnimationFrame(() => b.scrollIntoView({ block: 'nearest', inline: 'nearest' }));
  }
}

async function selectProfile(id) {
  if (ui.settings && ui.settings.profile === id) return;
  try {
    ui.settings = await invoke('profile_select', { id });
  } catch (e) {
    ui.banner = errText(e);
  }
  // the name pattern and folder may differ: a fresh suggestion unless the name was typed
  await refreshName(false);
  render();
  renderSettings();
}

// The pages that start another document when the profile splits the scan (not the first).
function cutSet(gone) {
  const cuts = new Set();
  const sizes = ui.parts.sizes;
  if (sizes.length < 2) return cuts;
  const kept = ui.pages.filter((p) => !gone.has(p.id));
  let at = 0;
  for (const size of sizes.slice(0, -1)) {
    at += size;
    if (kept[at]) cuts.add(kept[at].id);
  }
  return cuts;
}

// Asks how the pages split into documents with the active profile, when that may have changed.
function refreshParts(gone) {
  const p = activeProfile();
  const ids = ui.pages.filter((q) => !gone.has(q.id)).map((q) => q.id);
  const key = JSON.stringify([p && p.id, p && p.split, p && p.split_pages, p && p.format, ids]);
  if (key === ui.parts.key) return;
  ui.parts = { key, sizes: [] };
  if (!ids.length || !p || p.format === 'jpeg' || !p.split || p.split === 'off') return;
  invoke('part_sizes', { pages: ids }).then((sizes) => {
    if (ui.parts.key !== key) return;
    ui.parts.sizes = sizes;
    render();
  }, () => {});
}

// Asks for the automatic profile's documents (what each is, which profile saves it), when that
// may have changed.
function refreshAutoDocs(gone) {
  const p = activeProfile();
  const ids = ui.pages.filter((q) => !gone.has(q.id)).map((q) => q.id);
  const profiles = ((ui.settings && ui.settings.profiles) || []).map((q) => [q.id, q.name, q.use_for, q.automatic]);
  const key = JSON.stringify([p && p.id, p && p.split, p && p.split_pages, ids, profiles, I18N.lang]);
  if (key === ui.autoDocs.key) return;
  ui.autoDocs = { key, docs: [] };
  if (!ids.length || !p || !p.automatic) return;
  invoke('auto_docs', { pages: ids }).then((docs) => {
    if (ui.autoDocs.key !== key) return;
    ui.autoDocs.docs = docs;
    render();
  }, () => {});
}

// One row per document of the automatic profile: what it was recognised as, and the profile it
// is saved with (a choice).
function renderAutoDocs(box, docs, profiles, chosen, choose) {
  box.replaceChildren();
  docs.forEach((d, i) => {
    const row = document.createElement('label');
    row.className = 'autodoc';
    const text = document.createElement('span');
    text.textContent = T('auto.recognised', { n: i + 1, kind: d.kind_name, pages: plural(d.pages.length) });
    const sel = document.createElement('select');
    sel.className = 'input';
    for (const [id, name] of profiles) {
      const o = document.createElement('option');
      o.value = id;
      o.textContent = name;
      sel.append(o);
    }
    sel.value = chosen(d) || d.profile;
    sel.onchange = () => choose(d, sel.value);
    row.append(text, sel);
    box.append(row);
  });
  box.hidden = !docs.length;
}

function renderStrip(gone) {
  const strip = $('strip');
  strip.replaceChildren();
  const cuts = cutSet(gone);
  let n = 0;
  ui.pages.forEach((p, i) => {
    const out = gone.has(p.id);
    if (!out) n++;
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'thumb' + (i === ui.sel ? ' on' : '') + (out ? ' gone' : '') + (cuts.has(p.id) ? ' cut' : '');
    if (cuts.has(p.id)) b.title = T('strip.new_document');
    b.draggable = true;
    b.setAttribute('aria-label', out ? T('strip.show_gone') : T('strip.show_page', { n }));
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
    label.textContent = out ? T('strip.gone') : String(n);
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
  refreshParts(gone);
  refreshAutoDocs(gone);

  for (const v of ['viewMain', 'viewSettings', 'viewSetup', 'viewRecent']) $(v).hidden = true;
  $({ main: 'viewMain', settings: 'viewSettings', setup: 'viewSetup', recent: 'viewRecent' }[ui.view]).hidden = false;
  $('toSettings').hidden = ui.view !== 'main';
  $('toRecent').hidden = ui.view !== 'main';

  // centre area: exactly one of these
  const offline = !scanning && !has && !ui.saved && c.state !== 'connected';
  $('msgOffline').hidden = !offline;
  if (offline) {
    // ScanSnap Home holding the scanner and a missing profile can be fixed from here; another
    // user selected on the panel (not_selected) only at the scanner
    const ssh = c.state === 'busy' && c.scansnap_home;
    const prof = c.state === 'profile_missing';
    $('offlineTitle').textContent = c.state === 'searching' ? T('offline.searching')
      : c.state === 'not_selected' ? T('offline.not_selected')
      : c.state === 'busy' ? T('offline.busy')
      : prof ? T('offline.profile_missing') : T('offline.not_found');
    $('offlineText').textContent = c.state === 'searching' ? ''
      : ssh ? T('offline.ssh_text')
      : prof ? T('offline.profile_text')
      : c.text;
    $('endSsh').hidden = !ssh && ui.fixing !== 'ssh';
    $('endSsh').disabled = !!ui.fixing;
    $('endSsh').textContent = ui.fixing === 'ssh' ? T('offline.ending_ssh') : T('offline.end_ssh');
    $('rewriteProfile').hidden = !prof && ui.fixing !== 'profile';
    $('rewriteProfile').disabled = !!ui.fixing;
    $('rewriteProfile').textContent = ui.fixing === 'profile' ? T('offline.writing_profile') : T('offline.rewrite_profile');
    $('retry').hidden = c.state === 'searching';
    $('retry').disabled = !!ui.fixing;
    $('offlineError').hidden = !ui.fixError;
    $('offlineError').textContent = ui.fixError;
  }
  $('scanning').hidden = !(scanning && !has);
  const prep = preparing(c);
  $('scanningText').textContent = prep ? T('scan.preparing', prep) : T('scan.running');
  $('preview').hidden = !has;
  $('msgSaved').hidden = !(ui.saved && !has && !scanning);
  if (ui.saved) {
    const r = ui.saved;
    const several = r.documents > 1;
    $('savedTitle').textContent = r.failed ? T('saved.not_sent_title') : r.sent ? T('saved.paperless_title')
      : several ? T('saved.documents', { n: r.documents }) : T('saved.title');
    // a split scan: every file, one per line
    $('savedPath').textContent = several ? (r.paths || []).join('\n') : r.path || '';
    $('savedPath').classList.toggle('lines-pre', several);
    $('savedPath').hidden = !r.path;
    $('savedNote').textContent = r.note || '';
    $('savedNote').hidden = !r.note;
    $('savedNote').classList.toggle('err', !!r.failed);
    $('openPdf').hidden = !r.path || several;
    $('openDir').hidden = !r.path;
  }
  const dest = activeProfile();
  $('destHint').hidden = !sendsToPaperless(dest);
  $('destHint').textContent = sendsToPaperless(dest) ? (dest.destination === 'both' ? T('file.to_both') : T('file.to_paperless')) : '';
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
    $('keepBlank').textContent = p.keep ? T('page.drop') : T('page.keep');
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
  scanBtn.textContent = scanning ? T('scan.running') : has ? T('scan.add') : T('scan.start');
  scanBtn.disabled = scanning || c.state === 'not_paired';

  renderFolders();
  // the automatic profile: each document goes where its own profile says, named by its pattern
  const auto = isAutomatic();
  for (const id of ['name', 'folder', 'ocrMain', 'mainCrop']) $(id).closest('label').hidden = auto;
  const profiles = ((ui.settings && ui.settings.profiles) || []).filter((q) => !q.automatic).map((q) => [q.id, q.name]);
  if (auto && has && document.activeElement?.closest('#autoDocs') == null) {
    renderAutoDocs($('autoDocs'), ui.autoDocs.docs, profiles, (d) => ui.choices[d.pages[0]],
      (d, id) => { ui.choices[d.pages[0]] = id; });
  }
  $('autoDocs').hidden = !auto || !has || !ui.autoDocs.docs.length;
  $('mainCrop').checked = !!(ui.settings && ui.settings.crop);
  const sizes = ui.parts.sizes;
  $('summary').textContent = !has ? T('file.nothing')
    : sizes.length > 1 ? T('file.documents', { n: sizes.length, sizes: sizes.join(', ') })
    : gone.size ? T('file.blank_dropped', { pages: plural(kept), n: gone.size }) : plural(kept);
  $('dropBlank').checked = !!(ui.settings && ui.settings.drop_blank);
  $('saveBtn').disabled = !kept || scanning || ui.saving || (!auto && !$('name').value.trim());
  const jpeg = isJpeg();
  $('saveBtn').textContent = ui.savingLong ? (ui.settings.ocr && !jpeg ? T('file.reading_text') : T('file.saving'))
    : auto ? T('quick.save') : jpeg ? T('file.save_jpeg') : T('file.save');
  $('ocrMain').checked = !!(ui.settings && ui.settings.ocr) && !jpeg;
  $('ocrMain').disabled = ui.saving || jpeg;
}

// ---------- target folder ----------

// option value for "pick another folder": never a real path (those are absolute)
const OTHER_FOLDER = '*other*';

/// The folder the next PDF goes to: the one picked for this document, else the standard folder.
function targetFolder() {
  return ui.folder || (ui.settings ? ui.settings.folder : '');
}

/// Fills the folder choice: standard folder, the last used ones, the one picked for this document,
/// and "Other folder …".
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
    o.textContent = (f === ui.settings.folder ? T('folder.standard', { name }) : name) + (where ? `  —  ${where}` : '');
    o.title = f;
    sel.append(o);
  }
  const other = document.createElement('option');
  other.value = OTHER_FOLDER;
  other.textContent = T('folder.other');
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
    if (wasEmpty) ui.saved = null;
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
    // the pages arrive as 'pages-added', also when this window was closed meanwhile
    await invoke('scan');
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
  // the automatic profile names each document by its own profile's pattern
  if (!kept.length || (!name && !isAutomatic()) || ui.saving) return;
  ui.saving = true;
  $('saveError').hidden = true;
  render();
  // reading the text takes a moment per page: say so, but not for quick saves
  const slow = setTimeout(() => { ui.savingLong = true; render(); }, 300);
  try {
    const r = await invoke('save_pdf', {
      order: kept.map((p) => [p.id, rot(p.rot)]),
      name,
      folder: targetFolder(),
      choices: Object.entries(ui.choices).map(([first, id]) => [Number(first), id]),
    });
    if (r.error) {
      // a split scan: the documents before the failed one are saved, the rest stays here
      await invoke('discard', { ids: r.done });
      const done = new Set(r.done);
      ui.pages = ui.pages.filter((p) => !done.has(p.id));
      ui.undo = [];
      ui.sel = 0;
      throw r.error;
    }
    const saved = r.saved;
    await invoke('discard', { ids: ui.pages.map((p) => p.id).concat(ui.dropped) });
    ui.pages = []; ui.dropped = []; ui.undo = []; ui.banner = ''; ui.choices = {};
    ui.saved = saved;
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
    // the scan values went into the active profile too
    ui.settings = await invoke('settings_get');
    note(T('settings.saved'));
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

// the file name a pattern gives now; the German and English placeholder names both work. The
// placeholders filled from the document's text show made-up example values.
function example(pattern, ext) {
  const d = new Date();
  const pad = (x) => String(x).padStart(2, '0');
  const date = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  const time = `${pad(d.getHours())}-${pad(d.getMinutes())}`;
  const doc = [
    [['{docdate}', '{dokdatum}'], date],
    [['{sender}', '{absender}'], T('pattern.example_sender')],
    [['{type}', '{typ}'], T('pattern.example_type')],
    [['{subject}', '{betreff}'], T('pattern.example_subject')],
    [['{amount}', '{betrag}'], T('pattern.example_amount')],
    [['{shop}', '{haendler}'], T('pattern.example_shop')],
  ];
  let name = pattern || '';
  for (const [tags, value] of doc) for (const tag of tags) name = name.replaceAll(tag, value);
  return name
    .replaceAll('{datum}', date).replaceAll('{date}', date)
    .replaceAll('{zeit}', time).replaceAll('{time}', time)
    .replaceAll('{nr}', '1') + '.' + (ext || 'pdf');
}

// the hint under the file name field, with the placeholder names of the current language
function patternHint() {
  const name = (word) => '{' + word + '}';
  return T('settings.files.pattern_hint', {
    date: name(T('pattern.date')), time: name(T('pattern.time')), nr: name(T('pattern.nr')),
  });
}

// the placeholders filled from the document's text, one line each with what it gives
function docPatternHint() {
  const tag = (word) => '{' + word + '}';
  return [
    T('pattern.doc_hint'),
    T('pattern.docdate_hint', { tag: tag(T('pattern.docdate')) }),
    T('pattern.sender_hint', { tag: tag(T('pattern.sender')), example: T('pattern.example_sender') }),
    T('pattern.type_hint', { tag: tag(T('pattern.type')), example: T('pattern.example_type') }),
    T('pattern.subject_hint', { tag: tag(T('pattern.subject')), example: T('pattern.example_subject') }),
    T('pattern.amount_hint', { tag: tag(T('pattern.amount')), example: T('pattern.example_amount') }),
    T('pattern.shop_hint', { tag: tag(T('pattern.shop')), example: T('pattern.example_shop') }),
  ].join('\n');
}

function updateBusyText(u) {
  const p = ui.updateProgress;
  if (p && p.total && p.done >= p.total) return T('update.installing', { version: u.version });
  if (p && p.total) return T('update.downloading_pct', { version: u.version, pct: Math.floor((p.done / p.total) * 100) });
  return T('update.downloading', { version: u.version });
}

function renderUpdate() {
  const u = ui.update;
  const updated = !!u.updated_from;
  const show = updated || (!!u.version && ui.updateLater !== u.version);
  $('updateBar').hidden = !show;
  if (show && updated) {
    // first start after an update: say so once
    $('updateText').textContent = T('update.updated', { from: u.updated_from, to: u.current });
    $('updateNotesBtn').hidden = true;
    $('updateNotes').hidden = true;
    $('updateInstall').hidden = true;
    $('updateLater').hidden = false;
    $('updateLater').textContent = T('common.ok');
  } else if (show) {
    $('updateText').textContent = ui.updateBusy
      ? updateBusyText(u)
      : (ui.updateMsg && ui.view === 'main' ? ui.updateMsg : T('update.available', { version: u.version }));
    $('updateNotesBtn').hidden = !u.notes || ui.updateBusy;
    $('updateNotes').hidden = !ui.updateNotes || !u.notes;
    $('updateNotes').textContent = u.notes || '';
    $('updateInstall').hidden = false;
    $('updateInstall').disabled = ui.updateBusy;
    $('updateLater').hidden = ui.updateBusy;
    $('updateLater').textContent = T('update.later');
  }
  $('updateVersion').textContent = u.current ? T('update.installed', { version: u.current }) : '';
  $('updateState').textContent = ui.updateMsg;
}

async function updateCheckNow() {
  ui.updateMsg = T('common.searching');
  render();
  try {
    ui.update = await invoke('update_check');
    ui.updateLater = '';
    ui.updateMsg = ui.update.version ? T('update.version_available', { version: ui.update.version }) : T('update.up_to_date');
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
  $('autostart').checked = s.autostart;
  $('panelProfiles').checked = s.panel_profiles !== false;
  $('profilesHint').textContent = s.panel_profiles !== false ? T('profiles.hint') : T('profiles.hint_off');
  renderProfileList();
  renderOcr();
  if (document.activeElement !== $('language')) $('language').value = s.language || 'auto';
  const box = $('modes');
  box.replaceChildren();
  for (const m of modes()) {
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

// ---------- profiles in the settings ----------

function renderProfileList() {
  const s = ui.settings;
  const box = $('profileList');
  box.replaceChildren();
  const list = s.profiles || [];
  list.forEach((p, i) => {
    const row = document.createElement('div');
    row.className = 'prow' + (p.id === s.profile ? ' on' : '');
    row.innerHTML = '<span class="pname"><strong></strong><small></small></span>';
    row.querySelector('strong').textContent = p.name;
    if (p.id === s.profile) {
      const tag = document.createElement('span');
      tag.className = 'tag';
      tag.textContent = T('profiles.active');
      row.querySelector('strong').append(tag);
    }
    row.querySelector('small').textContent = profileInfo(p) + '  \u2014  ' + p.folder;
    row.querySelector('small').title = p.folder;
    // the automatic profile saves into its documents' profiles' folders
    if (p.automatic) {
      row.querySelector('small').textContent = profileInfo(p);
      row.querySelector('small').title = '';
    }
    const button = (text, cls, label, onclick, disabled) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'pill ghost' + (cls ? ' ' + cls : '');
      b.textContent = text;
      if (label) { b.setAttribute('aria-label', label); b.title = label; }
      b.disabled = !!disabled;
      b.onclick = onclick;
      row.append(b);
    };
    button('\u2191', 'arrow', T('profiles.up'), () => profileCall('profile_move', { id: p.id, up: true }), i === 0);
    button('\u2193', 'arrow', T('profiles.down'), () => profileCall('profile_move', { id: p.id, up: false }), i === list.length - 1);
    button(T('profiles.edit'), '', '', () => openEditor({ ...p }));
    button(T('profiles.delete'), '', '', () => profileCall('profile_delete', { id: p.id }), list.length < 2);
    box.append(row);
  });
}

// runs a profile command that returns the new settings
async function profileCall(cmd, args) {
  try {
    ui.settings = await invoke(cmd, args);
    note(T('settings.saved'));
  } catch (e) {
    note(errText(e), true);
  }
  await refreshName(false);
  renderSettings();
  render();
}

// --- editor ---

/** Panel icon numbers with a name (the ones ScanSnap Home's own profiles use). */
function panelIcons() {
  return [
    [7, T('profiles.icon.document')],
    [2, T('profiles.icon.card')],
    [12, T('profiles.icon.photo')],
    [24, T('profiles.icon.receipt')],
    [15, T('profiles.icon.magazine')],
  ];
}
const DEFAULT_PANEL_ICON = 7;
const MAX_PANEL_ICON = 30;
/** The most pages per document a profile splits after (as `MAX_SPLIT_PAGES` in Rust). */
const MAX_SPLIT_PAGES = 999;
const PHOTO_PANEL_ICON = 12;

/** What a profile can be for when the automatic profile chooses. */
function uses() {
  return [
    ['documents', T('profiles.use.documents')],
    ['receipts', T('profiles.use.receipts')],
    ['cards', T('profiles.use.cards')],
    ['photos', T('profiles.use.photos')],
    ['none', T('profiles.use.none')],
  ];
}
/** What a profile is for: as chosen, else (as `Profile::uses`) by its panel icon. */
function useOf(p) {
  if (p.use_for) return p.use_for;
  return { 7: 'documents', 2: 'cards', 24: 'receipts', 12: 'photos' }[p.panel_icon] || 'none';
}

/** Whether a profile cleans the background: as chosen, else (as `Profile::cleans_background`)
 * on for documents, off for JPEG files and the photo icon. */
function cleansBackground(p) {
  if (typeof p.clean_background === 'boolean') return p.clean_background;
  return p.format !== 'jpeg' && p.panel_icon !== PHOTO_PANEL_ICON;
}

function openEditor(p) {
  if (!Number.isInteger(p.panel_icon)) p.panel_icon = DEFAULT_PANEL_ICON;
  ui.edit = p;
  ui.editIconOther = !panelIcons().some(([n]) => n === p.panel_icon);
  const sel = $('peIcon');
  sel.replaceChildren(...[...panelIcons(), ['other', T('profiles.icon.other')]].map(([v, text]) => {
    const o = document.createElement('option');
    o.value = String(v);
    o.textContent = text;
    return o;
  }));
  sel.onchange = () => {
    ui.editIconOther = sel.value === 'other';
    if (!ui.editIconOther) p.panel_icon = Number(sel.value);
    $('peIconNr').value = String(p.panel_icon);
    renderEditor();
    if (ui.editIconOther) $('peIconNr').focus();
  };
  $('peIconNr').value = String(p.panel_icon);
  $('peTitle').textContent = p.id ? T('profiles.edit_title') : T('profiles.new');
  $('peName').value = p.name;
  $('pePattern').value = p.name_pattern;
  $('peCrop').checked = p.crop;
  $('peClean').checked = cleansBackground(p);
  $('peRotate').checked = p.auto_rotate;
  $('peBlank').checked = p.drop_blank;
  $('peOcr').checked = p.ocr;
  $('peMeta').checked = p.pdf_metadata !== false;
  if (!['off', 'separator', 'sheet', 'pages'].includes(p.split)) p.split = 'off';
  $('peSplit').replaceChildren(...[['off', T('profiles.split_off')], ['separator', T('profiles.split_separator')],
    ['sheet', T('profiles.split_sheet')], ['pages', T('profiles.split_pages')]].map(([v, text]) => {
    const o = document.createElement('option');
    o.value = v;
    o.textContent = text;
    return o;
  }));
  $('peSplit').value = p.split;
  $('peSplit').onchange = () => {
    p.split = $('peSplit').value;
    renderEditor();
    if (p.split === 'pages') $('peSplitPages').focus();
  };
  $('peSplitPages').value = String(Number.isInteger(p.split_pages) && p.split_pages > 0 ? p.split_pages : 2);
  p.use_for = useOf(p);
  $('peUse').replaceChildren(...uses().map(([v, text]) => {
    const o = document.createElement('option');
    o.value = v;
    o.textContent = text;
    return o;
  }));
  $('peUse').value = p.use_for;
  $('peUse').onchange = () => { p.use_for = $('peUse').value; };
  $('peReceipt').checked = !!p.receipt_csv;
  $('peCard').checked = !!p.card_vcard;
  $('peReceipt').onchange = renderEditor;
  $('peCard').onchange = renderEditor;
  $('peError').hidden = true;
  // the password is never sent to the window; it only learns whether one is stored
  $('pePw').value = '';
  $('pePw2').value = '';
  ui.editHasPw = false;
  // the same for Paperless's token
  if (!['folder', 'paperless', 'both'].includes(p.destination)) p.destination = 'folder';
  $('pePlUrl').value = p.paperless_url || '';
  $('pePlToken').value = '';
  $('pePlCorr').value = p.paperless_correspondent || '';
  $('pePlType').value = p.paperless_document_type || '';
  $('pePlTags').value = (p.paperless_tags || []).join(', ');
  $('pePlCheckText').textContent = '';
  $('pePlCheckText').classList.remove('err');
  ui.editHasToken = false;
  if (p.id) {
    invoke('profile_has_password', { id: p.id }).then((has) => {
      if (ui.edit !== p) return;
      ui.editHasPw = !!has;
      renderEditor();
    }, () => {});
    invoke('profile_has_token', { id: p.id }).then((has) => {
      if (ui.edit !== p) return;
      ui.editHasToken = !!has;
      renderEditor();
    }, () => {});
  }
  renderEditor();
  $('profEdit').hidden = false;
  $('peName').focus();
}

/** Resolutions the iX1600 scans at (150, 200, 300, 600 dpi, all tested on the device). */
const DPI_STEPS = [150, 200, 300, 600];

function segment(box, options, value, pick) {
  box.replaceChildren();
  for (const [v, text] of options) {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = text;
    b.className = v === value ? 'on' : '';
    b.setAttribute('aria-pressed', String(v === value));
    b.onclick = () => { pick(v); renderEditor(); };
    box.append(b);
  }
}

function renderEditor() {
  const p = ui.edit;
  if (!p) return;
  $('peFolder').textContent = p.folder;
  $('peFolder').title = p.folder;
  const jpeg = p.format === 'jpeg';
  $('peExample').textContent = T('settings.files.pattern_example', { name: example($('pePattern').value, jpeg ? 'jpg' : 'pdf') });
  $('peHint').textContent = patternHint();
  $('peDocHint').textContent = docPatternHint();
  // the scanner's own steps only: the slider snaps to them
  const step = DPI_STEPS.indexOf(p.dpi);
  $('peDpi').value = String(step < 0 ? 2 : step);
  $('peDpiValue').textContent = T('profiles.dpi', { dpi: p.dpi });
  $('peDpi').oninput = () => {
    p.dpi = DPI_STEPS[Number($('peDpi').value)];
    $('peDpiValue').textContent = T('profiles.dpi', { dpi: p.dpi });
  };
  segment($('peColor'), [['auto', T('common.auto_color')], ['color', T('common.color')], ['gray', T('common.gray')],
    ['black_white', T('common.black_white')]], p.color, (v) => { p.color = v; });
  // black and white only reaches PDFs; JPEG files of such pages are grey
  const colorHint = [];
  if (p.color === 'auto') colorHint.push(T('profiles.color_auto_hint'));
  if (p.color === 'black_white') colorHint.push(T('profiles.color_bw_hint'));
  if (jpeg && (p.color === 'auto' || p.color === 'black_white')) colorHint.push(T('profiles.color_jpeg_hint'));
  $('peColorHint').textContent = colorHint.join(' ');
  $('peColorHint').hidden = !colorHint.length;
  segment($('peSides'), [[true, T('profiles.duplex')], [false, T('profiles.simplex')]], p.duplex, (v) => { p.duplex = v; });
  segment($('peFormat'), [['pdf', T('profiles.pdf')], ['jpeg', T('profiles.jpeg')]], p.format, (v) => { p.format = v; });
  // PDF/A or a password, only for PDF (they exclude each other)
  const locked = p.pdf_protection === 'password';
  segment($('peProtect'), [['archive', T('profiles.archive')], ['password', T('profiles.with_password')]],
    locked ? 'password' : 'archive', (v) => { p.pdf_protection = v; });
  $('peProtectBox').hidden = jpeg;
  $('pePwBox').hidden = jpeg || !locked;
  const unchanged = ui.editHasPw ? T('profiles.password_unchanged') : '';
  $('pePw').placeholder = unchanged;
  $('pePw2').placeholder = unchanged;
  // the folder, Paperless or both (PDF only)
  segment($('peDest'), [['folder', T('profiles.dest_folder')], ['paperless', T('profiles.dest_paperless')], ['both', T('profiles.dest_both')]],
    p.destination, (v) => { p.destination = v; });
  const sends = !jpeg && p.destination !== 'folder';
  $('peDestBox').hidden = jpeg;
  $('peConsumeHint').hidden = sends;
  $('pePaperless').hidden = !sends;
  $('pePlToken').placeholder = ui.editHasToken ? T('profiles.password_unchanged') : '';
  $('pePlHttp').hidden = !/^\s*http:\/\//i.test($('pePlUrl').value);
  $('peIcon').value = ui.editIconOther ? 'other' : String(p.panel_icon);
  $('peIconNr').hidden = !ui.editIconOther;
  $('peIconHint').hidden = !ui.editIconOther;
  // a JPEG has no text layer: the switch keeps its value for when the profile saves PDF again
  $('peOcr').disabled = jpeg;
  $('peOcrRow').classList.toggle('off', jpeg);
  $('peOcrHint').hidden = !jpeg;
  $('peMeta').disabled = jpeg;
  $('peMetaRow').classList.toggle('off', jpeg);
  // JPEG files are one per page anyway: no splitting
  $('peSplitBox').hidden = jpeg;
  $('peSplitPages').hidden = p.split !== 'pages';
  const splitHint = p.split === 'separator' ? T('profiles.split_separator_hint') : p.split !== 'off' ? T('profiles.split_hint') : '';
  $('peSplitHint').textContent = splitHint;
  $('peSplitHint').hidden = !splitHint;
  $('peSplitPrint').hidden = p.split !== 'separator';
  $('peExtractHint').hidden = !($('peReceipt').checked || $('peCard').checked);
  // the automatic profile scans colour at 300 dpi on both sides; the documents' own profiles
  // decide everything else
  const auto = !!p.automatic;
  $('peAutoHint').hidden = !auto;
  const own = [$('peFolder').closest('.field'), $('pePattern').closest('label'), $('peDpi').closest('.field'),
    $('peColor').closest('.field'), $('peSides').closest('.field'), $('peFormat').closest('.field'),
    $('peUseBox'), $('peCrop').closest('label'), $('peClean').closest('label'), $('peRotate').closest('label'),
    $('peOcrRow'), $('peReceipt').closest('.pechecks')];
  for (const el of own) el.hidden = auto;
  if (auto) {
    for (const id of ['peProtectBox', 'pePwBox', 'peDestBox', 'pePaperless', 'peOcrHint', 'peExtractHint']) $(id).hidden = true;
  }
}

// "Test connection": GET /api/ with the token typed now, or the stored one
async function checkPaperless() {
  const p = ui.edit;
  if (!p) return;
  const out = $('pePlCheckText');
  out.classList.remove('err');
  out.textContent = T('profiles.paperless_checking');
  $('pePlCheck').disabled = true;
  try {
    out.textContent = await invoke('paperless_check', {
      url: $('pePlUrl').value.trim(),
      token: $('pePlToken').value.trim() || null,
      id: p.id || '',
    });
  } catch (e) {
    out.textContent = errText(e);
    out.classList.add('err');
  } finally {
    $('pePlCheck').disabled = false;
  }
}

function closeEditor() {
  ui.edit = null;
  $('pePw').value = '';
  $('pePw2').value = '';
  $('pePlToken').value = '';
  $('profEdit').hidden = true;
}

async function saveEditor() {
  const p = ui.edit;
  if (!p) return;
  let icon = p.panel_icon;
  if (ui.editIconOther) {
    icon = Number($('peIconNr').value.trim() || NaN);
    if (!Number.isInteger(icon) || icon < 1 || icon > MAX_PANEL_ICON) {
      $('peError').textContent = T('profiles.icon_range', { max: MAX_PANEL_ICON });
      $('peError').hidden = false;
      $('peIconNr').focus();
      return;
    }
  }
  let splitPages = p.split_pages;
  if (p.format !== 'jpeg' && p.split === 'pages') {
    splitPages = Number($('peSplitPages').value.trim() || NaN);
    if (!Number.isInteger(splitPages) || splitPages < 1 || splitPages > MAX_SPLIT_PAGES) {
      $('peError').textContent = T('profiles.split_pages_range', { max: MAX_SPLIT_PAGES });
      $('peError').hidden = false;
      $('peSplitPages').focus();
      return;
    }
  }
  let password = null;
  if (p.format !== 'jpeg' && p.pdf_protection === 'password') {
    const pw = $('pePw').value;
    const problem = pw !== $('pePw2').value ? T('profiles.password_mismatch')
      : !pw && !ui.editHasPw ? T('profiles.password_missing') : '';
    if (problem) {
      $('peError').textContent = problem;
      $('peError').hidden = false;
      $('pePw').focus();
      return;
    }
    password = pw || null;
  }
  let token = null;
  const tags = $('pePlTags').value.split(',').map((t) => t.trim()).filter(Boolean);
  if (sendsToPaperless(p)) {
    token = $('pePlToken').value.trim() || null;
    const problem = !$('pePlUrl').value.trim() ? T('paperless.error.no_url')
      : !token && !ui.editHasToken ? T('profiles.paperless_token_missing') : '';
    if (problem) {
      $('peError').textContent = problem;
      $('peError').hidden = false;
      $(!$('pePlUrl').value.trim() ? 'pePlUrl' : 'pePlToken').focus();
      return;
    }
  }
  const profile = {
    ...p,
    panel_icon: icon,
    name: $('peName').value.trim(),
    name_pattern: $('pePattern').value.trim() || DEFAULT_PATTERN,
    crop: $('peCrop').checked,
    clean_background: $('peClean').checked,
    auto_rotate: $('peRotate').checked,
    drop_blank: $('peBlank').checked,
    ocr: $('peOcr').checked,
    pdf_metadata: $('peMeta').checked,
    split: p.split,
    split_pages: splitPages,
    receipt_csv: $('peReceipt').checked,
    card_vcard: $('peCard').checked,
    use_for: p.use_for,
    paperless_url: $('pePlUrl').value.trim(),
    paperless_correspondent: $('pePlCorr').value.trim(),
    paperless_document_type: $('pePlType').value.trim(),
    paperless_tags: tags,
  };
  try {
    ui.settings = await invoke('profile_save', { profile, password, token });
  } catch (e) {
    $('peError').textContent = errText(e);
    $('peError').hidden = false;
    return;
  }
  closeEditor();
  note(T('settings.saved'));
  await refreshName(false);
  renderSettings();
  render();
}

// --- import from ScanSnap Home ---

const yesNo = (b) => (b ? T('import.yes') : T('import.no'));

async function importRead() {
  const msg = $('importMsg');
  msg.classList.remove('err');
  msg.textContent = T('import.reading');
  $('importBtn').disabled = true;
  let found;
  try {
    found = await invoke('import_read');
  } catch (e) {
    msg.textContent = errText(e);
    msg.classList.add('err');
    return;
  } finally {
    $('importBtn').disabled = false;
  }
  if (!found.length) { msg.textContent = T('import.none'); msg.classList.add('err'); return; }
  msg.textContent = '';
  ui.imported = found;
  const body = $('imBody');
  body.replaceChildren();
  for (const { profile: p, notes } of found) {
    const tr = document.createElement('tr');
    const cells = [
      p.name || T('import.no_name'),
      p.folder,
      T('profiles.dpi', { dpi: p.dpi }),
      colorName(p.color),
      p.duplex ? T('profiles.duplex') : T('profiles.simplex'),
      p.format === 'jpeg' ? T('profiles.info_jpeg') : T('profiles.pdf'),
      p.format === 'jpeg' ? '\u2013' : yesNo(p.ocr),
    ];
    cells.forEach((text, i) => {
      const td = document.createElement('td');
      td.textContent = text;
      if (i === 0) td.className = 'pname';
      if (i === 1) td.className = 'path';
      tr.append(td);
    });
    body.append(tr);
    if (notes.length) {
      const nr = document.createElement('tr');
      nr.className = 'notes';
      const td = document.createElement('td');
      td.colSpan = cells.length;
      const ul = document.createElement('ul');
      for (const n of notes) { const li = document.createElement('li'); li.textContent = n; ul.append(li); }
      td.append(ul);
      nr.append(td);
      body.append(nr);
    } else {
      tr.className = 'last';
    }
  }
  $('imError').hidden = true;
  $('importDlg').hidden = false;
  $('imReplace').focus();
}

function closeImport() {
  ui.imported = null;
  $('importDlg').hidden = true;
}

async function importApply(replace) {
  if (!ui.imported) return;
  const profiles = ui.imported.map((i) => i.profile);
  try {
    ui.settings = await invoke('import_apply', { profiles, replace });
  } catch (e) {
    $('imError').textContent = errText(e);
    $('imError').hidden = false;
    return;
  }
  closeImport();
  note(replace ? T('import.done_replaced', { n: profiles.length }) : T('import.done_added', { n: profiles.length }));
  await refreshName(false);
  renderSettings();
  render();
}

async function openSettings() {
  ui.view = 'settings';
  $('ip').value = await invoke('scanner_ip');
  $('testText').textContent = '';
  ui.autoToken = '';
  renderSettings();
  render();
  await loadOcr();
  await loadAuto();
}

// ---------- scripts and Home Assistant (local API, MQTT) ----------

async function loadAuto() {
  try {
    ui.auto = await invoke('automation_get');
  } catch (e) {
    ui.auto = null;
  }
  fillAuto();
  renderAuto();
}

// the fields from the settings (not while the user types in them)
function fillAuto() {
  const a = (ui.settings && ui.settings.automation) || {};
  $('autoApi').checked = !!a.api;
  $('autoPort').value = a.api_port || 8765;
  $('autoMqtt').checked = !!a.mqtt;
  $('autoUrl').value = a.mqtt_url || '';
  $('autoUser').value = a.mqtt_user || '';
  $('autoPass').value = '';
}

function renderAuto() {
  const v = ui.auto;
  const api = $('autoApi').checked;
  const mqtt = $('autoMqtt').checked;
  $('autoPort').disabled = !api;
  $('autoToken').hidden = !api || !v || !v.has_token;
  for (const id of ['autoUrl', 'autoUser', 'autoPass']) $(id).disabled = !mqtt;
  $('autoPass').placeholder = v && v.has_password ? T('settings.auto.unchanged') : '';
  let apiText = '';
  if (v && v.api) apiText = T('settings.auto.api_running', { addr: v.api });
  else if (v && v.api_error) apiText = v.api_error;
  $('autoApiState').textContent = apiText;
  $('autoApiState').classList.toggle('err', !!(v && v.api_error && !v.api));
  $('autoTokenBox').hidden = !ui.autoToken;
  $('autoTokenText').textContent = ui.autoToken || '';
  let mqttText = '';
  if (v && v.mqtt === 'connected') mqttText = T('settings.auto.mqtt_connected');
  else if (v && v.mqtt === 'connecting') mqttText = T('settings.auto.mqtt_connecting');
  else if (v && v.mqtt === 'failed') mqttText = T('settings.auto.mqtt_failed', { error: v.mqtt_error || '' });
  $('autoMqttState').textContent = mqttText;
}

async function saveAuto() {
  const automation = {
    api: $('autoApi').checked,
    api_port: Number($('autoPort').value) || 0,
    mqtt: $('autoMqtt').checked,
    mqtt_url: $('autoUrl').value.trim(),
    mqtt_user: $('autoUser').value.trim(),
  };
  // empty password field: keep the stored one
  const pass = $('autoPass').value;
  $('autoError').hidden = true;
  $('autoSave').disabled = true;
  try {
    ui.auto = await invoke('automation_set', { automation, mqttPassword: pass ? pass : null });
    if (ui.auto.token) ui.autoToken = ui.auto.token;
    ui.settings = await invoke('settings_get');
    fillAuto();
    note(T('settings.saved'));
    // the broker answers a moment later
    if (automation.mqtt) setTimeout(refreshAuto, 2500);
  } catch (e) {
    $('autoError').textContent = errText(e);
    $('autoError').hidden = false;
  } finally {
    $('autoSave').disabled = false;
  }
  renderAuto();
}

async function refreshAuto() {
  if (ui.view !== 'settings') return;
  try {
    ui.auto = await invoke('automation_get');
  } catch (e) {
    return;
  }
  renderAuto();
}

async function newToken() {
  $('autoError').hidden = true;
  try {
    ui.auto = await invoke('automation_new_token');
    ui.autoToken = ui.auto.token || '';
  } catch (e) {
    $('autoError').textContent = errText(e);
    $('autoError').hidden = false;
  }
  renderAuto();
}

// asks for the installed and missing languages anew (they change with the choice)
async function loadOcr() {
  try {
    ui.ocr = await invoke('ocr_languages');
  } catch (e) {
    ui.ocr = null;
  }
  renderOcr();
}

async function setOcr(list) {
  await saveSettings({ ocr_languages: list });
  await loadOcr();
}

// The text recognition's languages: automatic, or the chosen ones (the first is the main
// language). Says how to add languages and which wanted ones are missing.
function renderOcr() {
  const s = ui.settings;
  if (!s) return;
  const o = ui.ocr || { system: '', installed: [], missing: [] };
  const chosen = s.ocr_languages || [];
  const same = (a, b) => a.toLowerCase() === b.toLowerCase();
  const pick = chosen.length > 0;
  $('ocrAuto').checked = !pick;
  $('ocrPick').checked = pick;
  $('ocrPick').disabled = !pick && !o.installed.length;
  const auto = { windows: T('settings.ocr.auto_windows'), tesseract: T('settings.ocr.auto_tesseract') }[o.system];
  $('ocrAutoHint').textContent = auto || '';
  $('ocrAutoHint').hidden = !auto;
  // the installed languages, and chosen ones that are no longer installed (to untick them)
  const rows = o.installed.map((l) => ({ tag: l.tag, name: l.name }));
  for (const tag of chosen) {
    if (rows.some((r) => same(r.tag, tag))) continue;
    const m = o.missing.find((x) => same(x.tag, tag));
    rows.push({ tag, name: m ? m.name : tag });
  }
  const box = $('ocrList');
  box.replaceChildren();
  box.hidden = !pick;
  $('ocrPickHint').hidden = !pick;
  for (const r of rows) {
    const l = document.createElement('label');
    l.className = 'check';
    l.innerHTML = '<input type="checkbox"><span></span>';
    const input = l.querySelector('input');
    const at = chosen.findIndex((t) => same(t, r.tag));
    input.checked = at >= 0;
    const span = l.querySelector('span');
    span.textContent = r.name;
    if (at === 0 && chosen.length > 1) {
      const tag = document.createElement('span');
      tag.className = 'tag';
      tag.textContent = T('settings.ocr.main');
      span.append(tag);
    }
    input.onchange = () => setOcr(input.checked ? [...chosen, r.tag] : chosen.filter((t) => !same(t, r.tag)));
    box.append(l);
  }
  // wanted languages without text recognition: how to add them
  const missing = o.missing || [];
  $('ocrLang').hidden = !missing.length;
  if (missing.length) {
    const names = missing.map((l) => l.name).join(', ');
    if (o.system === 'windows') {
      // the commands Microsoft documents for OCR language packs (PowerShell as administrator)
      $('ocrLangText').textContent = T('settings.ocr_lang.missing', { languages: names });
      $('ocrLangCmd').textContent = missing
        .map((l) => l.tag.replace(/[^A-Za-z0-9-]/g, ''))
        .map((tag) => `Get-WindowsCapability -Online | Where-Object { $_.Name -Like 'Language.OCR*${tag}*' } | Add-WindowsCapability -Online`)
        .join('\n');
    } else {
      $('ocrLangText').textContent = T('settings.ocr_lang.missing_tesseract', { languages: names });
      $('ocrLangCmd').textContent = aptInstall(missing.map((l) => l.tag));
    }
  }
  // how to add more languages
  const add = {
    windows: [T('settings.ocr.add_windows'), ''],
    tesseract: [T('settings.ocr.add_tesseract'), 'sudo apt install tesseract-ocr-fra'],
    missing: [T('settings.ocr.no_tesseract'), 'sudo apt install tesseract-ocr tesseract-ocr-deu tesseract-ocr-eng'],
  }[o.system];
  $('ocrAdd').hidden = !add;
  if (add) {
    $('ocrAddText').textContent = add[0];
    $('ocrAddCmd').textContent = add[1];
    $('ocrAddCmd').hidden = !add[1];
  }
}

// The Debian/Ubuntu packages of Tesseract languages (`chi_sim` is `tesseract-ocr-chi-sim`).
function aptInstall(tags) {
  const packages = tags
    .filter((t) => /^[A-Za-z0-9_]+$/.test(t))
    .map((t) => 'tesseract-ocr-' + t.toLowerCase().replace(/_/g, '-'));
  return packages.length ? 'sudo apt install ' + packages.join(' ') : '';
}

// Choosing languages starts with the one of the window's language, if installed.
function pickOcr() {
  const o = ui.ocr || { installed: [] };
  const lang = (document.documentElement.lang || 'de').slice(0, 2).toLowerCase();
  const three = { de: 'deu', en: 'eng' }[lang];
  const first = o.installed.find((l) => l.tag.toLowerCase().startsWith(lang + '-') || l.tag === three || l.tag.toLowerCase() === lang)
    || o.installed[0];
  if (first) setOcr([first.tag]);
  else renderOcr();
}

// ---------- setup ----------

function setupStep(step, text, error) {
  ui.setupStep = step;
  for (let i = 1; i <= 3; i++) $('st' + i).classList.toggle('on', i <= step);
  $('setupTitle').textContent = step === 3 ? T('setup.done') : T('setup.title');
  $('setupText').textContent = text;
  $('setupPair').hidden = step !== 1;
  $('setupImport').hidden = step !== 1;
  $('setupDone').hidden = step !== 3;
  $('setupError').hidden = !error;
  $('setupError').textContent = error || '';
}

const setupStart = () => T('setup.start');
const setupSelect = () => T('setup.select');

async function setupPair() {
  setupStep(2, T('setup.pairing'));
  $('setupPair').disabled = true;
  try {
    const r = await invoke('pair');
    if (r.profile_written) setupStep(3, T('setup.ready'));
    else setupStep(2, setupSelect());
  } catch (e) {
    setupStep(1, setupStart(), errText(e));
  } finally {
    $('setupPair').disabled = false;
  }
}

// ---------- backup ----------

// file dialogs cannot be clicked headless: the test driver sets a path (only fake builds use it)
const testPath = () => window.__onyxTestPath || null;

const idPlan = (plan) => ({
  take: T('restore.id_take'),
  same: T('restore.id_same'),
  kept: T('restore.id_kept'),
  none: T('restore.id_none'),
})[plan];

function settingsSummary(s) {
  const scan = T('restore.scan_summary', {
    color: s.color === false ? T('common.gray') : T('common.color'),
    dpi: s.dpi,
    sides: s.duplex ? T('restore.duplex') : T('restore.simplex'),
  });
  return [s.folder, example(s.name_pattern), scan].join('\n');
}

async function backupSave() {
  try {
    const p = await invoke('backup_save', { path: testPath() });
    if (p) note(T('settings.start.saved', { path: p }));
  } catch (e) { note(errText(e), true); }
}

// diagnostics for a bug report: written redacted by the app, the dialog picks the file
async function diagSave() {
  try {
    const p = await invoke('diag_save', { path: testPath() });
    if (p) note(T('settings.diag.saved', { path: p }));
  } catch (e) { note(errText(e), true); }
}

// where the import was started: 'setup' or 'settings'
function restoreError(text) {
  if (ui.view === 'setup') setupStep(1, setupStart(), text);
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
      ? T('restore.nothing_kept')
      : T('restore.nothing'));
    return;
  }
  ui.restore = pick;
  $('rsId').textContent = idPlan(info.identity);
  const s = info.settings;
  $('rsSetLabel').hidden = $('rsSet').hidden = !s;
  $('rsSet').textContent = s ? (info.settings_differ ? settingsSummary(s) : T('restore.same')) : '';
  $('rsReplaceRow').hidden = !(s && info.settings_differ);
  $('rsReplace').checked = true;
  $('rsHint').hidden = !(s && info.settings_differ && info.folder_missing);
  $('rsHint').textContent = T('restore.folder_missing');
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
  if (done.identity === 'take') parts.push(T('restore.done_id_taken'));
  if (done.identity === 'kept') parts.push(T('restore.done_id_kept'));
  if (done.settings_replaced) parts.push(T('restore.done_settings'));
  const text = parts.join(', ') || T('restore.done_nothing');
  if (ui.view === 'setup') {
    if (done.identity === 'take') setupStep(2, T('restore.done_connecting', { text }));
    else setupStep(1, T('restore.done_sentence', { text }));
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
  if (s === 'not_selected') setupStep(2, setupSelect());
  if ((s === 'connected' || s === 'profile_missing') && !setupOnState.running) {
    // selected now (still without a profile): pair once more so the Onyxscan profile is
    // written for this user
    setupOnState.running = true;
    try {
      const r = await invoke('pair');
      if (r.profile_written) setupStep(3, T('setup.ready'));
    } catch (e) {
      setupStep(2, setupSelect(), errText(e));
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
    if (!r.profile_written) throw new Error(T('offline.profile_not_written'));
    return invoke('test_connection');
  });
}

// ---------- wiring ----------

// ---------- recently saved ----------

// when a document was saved (seconds since 1970), in the window's language
function savedAt(secs) {
  const d = new Date(secs * 1000);
  try {
    return d.toLocaleString(I18N.lang, { dateStyle: 'medium', timeStyle: 'short' });
  } catch (e) {
    return d.toLocaleString();
  }
}

// two folders written alike: without a separator at the end, in any case (Windows)
function sameFolder(a, b) {
  const norm = (f) => (f || '').replace(/[\\/]+$/, '').toLowerCase();
  return norm(a) === norm(b);
}

// profiles whose folder a document can move to: another folder than its own, each folder once
function moveTargets(e) {
  const seen = [];
  const out = [];
  for (const p of (ui.settings && ui.settings.profiles) || []) {
    if (!p.folder || sameFolder(p.folder, e.folder) || seen.some((f) => sameFolder(f, p.folder))) continue;
    seen.push(p.folder);
    out.push(p);
  }
  return out;
}

async function openRecent() {
  ui.view = 'recent';
  ui.recentEdit = null;
  ui.recentError = null;
  render();
  await loadRecent();
}

async function loadRecent() {
  try {
    ui.recent = await invoke('recent_list');
  } catch (e) {
    ui.recent = [];
  }
  // an entry being changed may have left the list
  if (ui.recentEdit && !ui.recent.some((e) => e.id === ui.recentEdit.id)) ui.recentEdit = null;
  renderRecent();
}

function renderRecent() {
  const list = ui.recent || [];
  $('recentEmpty').hidden = list.length > 0;
  const box = $('recentList');
  // typing in the edit box goes on after the list was drawn again (e.g. a scan saved meanwhile)
  const typing = document.activeElement && box.contains(document.activeElement)
    && document.activeElement.classList.contains('input');
  box.replaceChildren(...list.map(recentRow));
  const input = box.querySelector('.redit .input');
  if (input && (ui.recentFocus || typing)) {
    input.focus();
    if (ui.recentFocus && input.select) input.select();
  }
  ui.recentFocus = false;
}

// the name a rename starts from: without the extension and, for one file per page, the page's
// number (the files get _01, _02 … again)
function renameStart(e) {
  const stem = e.name.replace(/\.[^.]*$/, '');
  return e.files.length > 1 ? stem.replace(/_\d+$/, '') : stem;
}

function startEdit(e, kind) {
  const targets = moveTargets(e);
  ui.recentEdit = { id: e.id, kind, value: kind === 'rename' ? renameStart(e) : (targets[0] ? targets[0].id : '') };
  ui.recentError = null;
  ui.recentFocus = true;
  renderRecent();
}

function cancelEdit() {
  ui.recentEdit = null;
  ui.recentError = null;
  renderRecent();
}

async function submitEdit() {
  const edit = ui.recentEdit;
  if (!edit || ui.recentBusy || !edit.value) return;
  ui.recentBusy = true;
  ui.recentError = null;
  renderRecent();
  try {
    if (edit.kind === 'rename') await invoke('recent_rename', { id: edit.id, name: edit.value });
    else await invoke('recent_move', { id: edit.id, profile: edit.value });
    ui.recentEdit = null;
  } catch (err) {
    ui.recentError = { id: edit.id, text: errText(err) };
    ui.recentFocus = edit.kind === 'rename';
  } finally {
    ui.recentBusy = false;
  }
  await loadRecent();
}

// open, show in the folder, take off the list; a file gone meanwhile shows as missing then
async function recentCall(cmd, id) {
  ui.recentError = null;
  try {
    await invoke(cmd, { id });
  } catch (err) {
    ui.recentError = { id, text: errText(err) };
  }
  if (cmd === 'recent_remove' || ui.recentError) await loadRecent();
  else renderRecent();
}

function recentRow(e) {
  const row = document.createElement('div');
  row.className = 'rrow' + (e.missing ? ' missing' : '');
  const info = document.createElement('div');
  info.className = 'rinfo';
  const name = document.createElement('span');
  name.className = 'rname';
  name.textContent = e.name;
  name.title = e.name;
  const mark = (cls, text) => {
    const m = document.createElement('span');
    m.className = cls;
    m.textContent = text;
    name.append(m);
  };
  if (e.files.length > 1) mark('tag', T('recent.files', { n: e.files.length }));
  if (e.missing) mark('gone', T('recent.missing_badge'));
  info.append(name);
  const line = (text) => {
    const l = document.createElement('small');
    l.textContent = text;
    l.title = text;
    info.append(l);
  };
  line(T('recent.meta', { time: savedAt(e.time), profile: e.profile_name, pages: plural(e.pages) }));
  if (e.folder) line(e.folder);
  if (e.paperless_task) line(T('recent.sent', { task: e.paperless_task }));
  else if (e.destination !== 'folder') line(T('recent.not_sent'));
  row.append(info);

  const edit = ui.recentEdit && ui.recentEdit.id === e.id ? ui.recentEdit : null;
  const actions = document.createElement('div');
  actions.className = 'ractions';
  const button = (box, text, cls, onclick, disabled) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = cls;
    b.textContent = text;
    b.disabled = !!disabled || ui.recentBusy;
    b.onclick = onclick;
    box.append(b);
    return b;
  };
  if (e.missing) {
    button(actions, T('recent.remove'), 'pill ghost', () => recentCall('recent_remove', e.id));
  } else if (e.files.length) {
    button(actions, T('common.open'), 'pill ghost', () => recentCall('recent_open', e.id));
    button(actions, T('recent.show_folder'), 'pill ghost', () => recentCall('recent_show', e.id));
    button(actions, T('recent.rename'), 'pill ghost', () => startEdit(e, 'rename'), !!edit);
    button(actions, T('recent.move'), 'pill ghost', () => startEdit(e, 'move'), !!edit);
  }
  row.append(actions);
  if (e.missing) {
    const h = document.createElement('div');
    h.className = 'hint';
    h.textContent = T('recent.missing_text');
    row.append(h);
  }

  if (edit && !e.missing) {
    const box = document.createElement('div');
    box.className = 'redit';
    if (edit.kind === 'rename') {
      const input = document.createElement('input');
      input.className = 'input';
      input.type = 'text';
      input.spellcheck = false;
      input.value = edit.value;
      input.setAttribute('aria-label', T('recent.rename'));
      input.disabled = ui.recentBusy;
      input.oninput = () => { edit.value = input.value; };
      input.onkeydown = (ev) => {
        if (ev.key === 'Enter') submitEdit();
        if (ev.key === 'Escape') cancelEdit();
      };
      box.append(input);
      button(box, T('recent.rename'), 'white', submitEdit);
    } else {
      const targets = moveTargets(e);
      if (targets.length) {
        const sel = document.createElement('select');
        sel.className = 'input';
        sel.setAttribute('aria-label', T('recent.move_to'));
        sel.title = T('recent.move_to');
        for (const p of targets) {
          const o = document.createElement('option');
          o.value = p.id;
          o.textContent = `${p.name}  \u2014  ${p.folder}`;
          sel.append(o);
        }
        sel.value = edit.value;
        sel.disabled = ui.recentBusy;
        sel.onchange = () => { edit.value = sel.value; };
        sel.onkeydown = (ev) => { if (ev.key === 'Escape') cancelEdit(); };
        box.append(sel);
        button(box, T('recent.move'), 'white', submitEdit);
      } else {
        const h = document.createElement('span');
        h.className = 'hint';
        h.textContent = T('recent.no_other_folder');
        box.append(h);
      }
    }
    button(box, T('common.cancel'), 'outline', cancelEdit);
    row.append(box);
  }
  if (ui.recentError && ui.recentError.id === e.id) {
    const err = document.createElement('div');
    err.className = 'err';
    err.setAttribute('role', 'alert');
    err.textContent = ui.recentError.text;
    row.append(err);
  }
  return row;
}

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
  $('autoApi').onchange = renderAuto;
  $('autoMqtt').onchange = renderAuto;
  $('autoSave').onclick = saveAuto;
  $('autoToken').onclick = newToken;
  $('retry').onclick = async () => {
    ui.conn = { ...ui.conn, state: 'searching', text: T('status.searching') };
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
  $('openPdf').onclick = () => { if (ui.saved && ui.saved.path) invoke('open_file', { path: ui.saved.path }); };
  $('openDir').onclick = () => invoke('open_folder', { path: ui.savedFolder || ui.settings.folder });
  $('nextDoc').onclick = () => { ui.saved = null; render(); };

  document.addEventListener('keydown', (e) => {
    if (ui.view !== 'main' || e.target.tagName === 'INPUT' || !ui.pages.length) return;
    if (e.key === 'ArrowLeft' && ui.sel > 0) { ui.sel--; render(); }
    else if (e.key === 'ArrowRight' && ui.sel < ui.pages.length - 1) { ui.sel++; render(); }
    else if (e.key === 'Delete') $('remove').onclick();
    else if (e.key === 'r' || e.key === 'R') $('rotate').onclick();
    else if (e.key === 'z' && e.ctrlKey) $('undo').onclick();
  });

  // recently saved
  $('toRecent').onclick = openRecent;
  $('recentBack').onclick = () => { ui.view = 'main'; ui.recentEdit = null; render(); };

  // settings
  $('toSettings').onclick = openSettings;
  $('back').onclick = () => { ui.view = 'main'; render(); };
  $('autostart').onchange = () => saveSettings({ autostart: $('autostart').checked });
  $('panelProfiles').onchange = () => saveSettings({ panel_profiles: $('panelProfiles').checked });
  $('ocrMain').onchange = () => saveSettings({ ocr: $('ocrMain').checked });
  $('ocrAuto').onchange = () => setOcr([]);
  $('ocrPick').onchange = pickOcr;
  $('language').onchange = () => {
    // the window reloads in the new language: come back to the settings
    sessionStorage.setItem('onyxscan.view', 'settings');
    saveSettings({ language: $('language').value });
  };
  $('ip').onchange = async () => {
    try { await invoke('set_scanner_ip', { ip: $('ip').value }); note(T('settings.saved')); }
    catch (e) { note(errText(e), true); }
  };
  $('testConn').onclick = async () => {
    $('testText').textContent = T('settings.scanner.connecting');
    try {
      await invoke('set_scanner_ip', { ip: $('ip').value });
      ui.conn = await invoke('test_connection');
      $('testText').textContent = ui.conn.state === 'connected' ? T('status.connected') : ui.conn.text;
      $('ip').value = await invoke('scanner_ip');
    } catch (e) { $('testText').textContent = errText(e); }
    render();
  };
  $('searchBtn').onclick = async () => {
    $('testText').textContent = T('common.searching');
    const { found, other } = await invoke('search');
    const parts = [];
    if (found.length) { $('ip').value = found[0]; parts.push(T('settings.scanner.found', { list: found.join(', ') })); }
    else if (!other.length) parts.push(T('settings.scanner.none_found'));
    if (other.length) {
      const list = other.map((o) => `${o.model || T('settings.scanner.unknown_model', { tag: o.tag })} (${o.ip})`).join(', ');
      parts.push(T('settings.scanner.unsupported', { list }));
    }
    $('testText').textContent = parts.join(' · ');
  };
  $('backupSave').onclick = backupSave;
  $('diagSave').onclick = diagSave;
  $('backupLoad').onclick = backupLoad;
  $('rsOk').onclick = () => { if (ui.restore) backupImport(ui.restore.path, $('rsReplace').checked && !$('rsReplaceRow').hidden); };
  $('rsCancel').onclick = closeRestore;
  $('restore').onkeydown = (e) => { if (e.key === 'Escape') closeRestore(); };
  // profiles
  $('profileNew').onclick = () => {
    const a = activeProfile() || {};
    // a copy of the automatic profile is an ordinary one
    openEditor({ ...a, id: '', panel_icon: DEFAULT_PANEL_ICON, name: T('profiles.copy_name', { name: a.name || '' }).trim(),
      automatic: false, use_for: a.automatic ? 'none' : a.use_for });
  };
  $('peFolderBtn').onclick = async () => {
    const f = await invoke('pick_folder');
    if (f && ui.edit) { ui.edit.folder = f; renderEditor(); }
  };
  $('pePattern').oninput = renderEditor;
  $('peSave').onclick = saveEditor;
  $('pePlUrl').oninput = () => { $('pePlHttp').hidden = !/^\s*http:\/\//i.test($('pePlUrl').value); };
  $('pePlCheck').onclick = checkPaperless;
  $('peSplitPrint').onclick = () => {
    invoke('separator_sheet').catch((e) => { $('peError').textContent = errText(e); $('peError').hidden = false; });
  };
  $('peCancel').onclick = closeEditor;
  $('peName').onkeydown = (e) => { if (e.key === 'Enter') saveEditor(); };
  $('profEdit').onkeydown = (e) => { if (e.key === 'Escape') closeEditor(); };
  $('importBtn').onclick = importRead;
  $('imReplace').onclick = () => importApply(true);
  $('imAdd').onclick = () => importApply(false);
  $('imCancel').onclick = closeImport;
  $('importDlg').onkeydown = (e) => { if (e.key === 'Escape') closeImport(); };
  $('repair').onclick = () => { ui.view = 'setup'; setupStep(1, setupStart()); render(); };

  // setup
  $('setupPair').onclick = setupPair;
  $('setupImport').onclick = backupLoad;
  $('setupDone').onclick = () => { ui.view = 'main'; render(); };
}

async function start() {
  await loadTexts();
  wire();
  ui.settings = await invoke('settings_get');
  ui.conn = await invoke('status');
  if (!(await invoke('has_identity'))) {
    ui.view = 'setup';
    setupStep(1, setupStart());
  } else if (sessionStorage.getItem('onyxscan.view') === 'settings') {
    // reloaded after switching the language there
    await openSettings();
  }
  sessionStorage.removeItem('onyxscan.view');
  await refreshName(true);
  restoreDoc(await invoke('main_restore'));
  ui.update = await invoke('update_known');
  render();

  await listen('scanner-state', (e) => {
    ui.conn = e.payload;
    if (ui.conn.state === 'connected') ui.fixError = '';
    if (ui.conn.state === 'not_paired' && ui.view === 'main') { ui.view = 'setup'; setupStep(1, setupStart()); }
    render();
    setupOnState();
  });
  await listen('pages-added', (e) => { if (ui.view !== 'main') ui.view = 'main'; addPages(e.payload); });
  await listen('start-scan', () => { ui.view = 'main'; doScan(); });
  await listen('update-available', (e) => { ui.update = e.payload; render(); });
  // a button scan took the profile chosen on the scanner's panel: the profile bar follows
  await listen('settings-changed', async (e) => {
    ui.settings = e.payload;
    await refreshName(false);
    renderSettings();
    render();
  });
  await listen('update-progress', (e) => { ui.updateProgress = e.payload; render(); });
  // a document saved, renamed, moved or taken off the list (from any window or the tray)
  await listen('history-changed', () => { if (ui.view === 'recent') loadRecent(); });
  await listen('show-recent', openRecent);
  // listening now: scans that came while the window was closed, a scan asked for from the tray
  const waiting = await invoke('main_ready');
  for (const r of waiting.pages) { if (ui.view !== 'main') ui.view = 'main'; addPages(r); }
  if (waiting.start_scan) { ui.view = 'main'; doScan(); }
  else if (waiting.show_recent) openRecent();
}

start();
