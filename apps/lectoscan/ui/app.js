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
  pages: [],          // { id, rot, blank, keep, orig?, joined? }: blank pages are left out unless kept;
                      // orig: the page as prepared automatically before a frame of the user's own,
                      // joined: the two pages a joined page was made of

  sel: 0,             // index into pages
  undo: [],           // stack of { pages, sel }, newest last
  dropped: [],        // ids removed from the document, freed on save / next
  banner: '',
  saved: null,        // what the last save did: { path, sent, failed, note }
  folder: '',         // target folder for the current document ('' = standard folder)
  nameTouched: false,
  busy: false,        // scan from this window running
  cancelled: 0,       // the scan Cancel was clicked for, until the app says so itself
  saving: false,      // save from this window running
  savingLong: false,  // …for a moment already: the button says so
  fixing: '',         // 'ssh' or 'profile' while that button's work runs
  fixError: '',
  setupStep: 1,
  // opened from the settings, not on its own
  setupAsked: false,
  restore: null,      // picked backup waiting for confirmation: { path, info }
  update: { current: '', version: null, notes: null }, // from update_known / update-available
  updateLater: '',    // version the user put off in this window
  unsent: [],       // finished documents a place did not take yet
  unsentSure: '',   // the one whose Discard was clicked once
  unsentError: null, // { id, text }
  rescue: null,     // pages not saved when Lectoscan ended: { pages, scanned, cut, busy, sure }
  glassLater: false, // the hint about the glass was put off until it is clean again
  rollerLater: false, // the roller set reminder was put off in this window
  updateNotes: false, // release notes shown
  updateBusy: false,  // downloading and installing
  updateProgress: null, // { done, total } of the download
  updateMsg: '',      // result of the last check or install attempt
  edit: null,         // profile in the editor (a copy; id '' for a new one)
  editIconOther: false, // the editor's panel icon is a number of its own, not a named one
  editHasPw: false,   // a PDF password is stored for the profile in the editor
  editHasS3: false, // an S3 secret key is stored for the profile in the editor
  editHasDavPw: false, // a WebDAV password is stored for the profile in the editor
  editHasToken: false, // a Paperless token is stored for the profile in the editor
  imported: null,     // profiles found in ScanSnap Home, waiting for a choice
  parts: { key: '', sizes: [] }, // page counts of the documents saving makes (split scans)
  recent: [],         // recently saved documents (newest first), as recent_list gives them
  recentEdit: null,   // { id, kind: 'rename' | 'move', value } while a row is being changed
  recentSure: null,   // the document whose Delete was clicked once
  recentError: null,  // { id, text }: what went wrong in that row
  recentBusy: false,  // a rename or move runs
  recentFocus: false, // the edit box was just opened: focus it
  autoDocs: { key: '', docs: [] }, // the automatic profile's documents (see auto_docs)
  choices: {},        // profile chosen by hand per document of the automatic profile, by first page
  offer: { key: '', id: '', list: [] }, // targets to tick when the active profile asks where to save
  picked: new Map(),  // …the user's ticks, by target
  extraTargets: [],   // …folders chosen with "Choose folder …"
  ticked: [],         // …the targets ticked now
  marked: new Set(),  // pages chosen besides the selected one (Ctrl+click), for joining
  editing: false,     // a page edit asks the app (join, add, move)
  editError: '',      // why the last page edit failed
  onlyMarked: false,  // the strip shows only the pages with a hint ("Check marked pages")
  textModels: null,   // { ready, active }: the PaddleOCR models
  modelsProgress: null, // { done, total } of their download
  ocrLangs: [],       // the installed text recognition languages, for reading again
};

// What was read from the document, to correct before saving, and the hints about its pages
// (fields.js); made in start().
let review = null;
let marks = null;

// The document's pages as saved now: [id, turn], blank ones left out as the switch says.
function keptOrder() {
  const gone = goneSet();
  return ui.pages.filter((p) => !gone.has(p.id)).map((p) => [p.id, rot(p.rot)]);
}

// Asks for the fields again when the pages or what the profile takes from the document changed.
function refreshReview() {
  if (!review) return;
  const p = activeProfile();
  const s = ui.settings;
  review.refresh([p && p.id, p && p.name_pattern, p && p.pdf_metadata, p && p.receipt_csv, p && p.card_vcard,
    p && p.format, p && p.automatic, s && s.name_pattern, I18N.lang]);
}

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
// the active profile asks where to save after the scan (not the automatic one: each of its
// documents goes where its own profile says)
const asksTargets = () => { const p = activeProfile(); return !!p && !!p.ask_targets && !p.automatic; };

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
  const folders = targetFolders(p).length;
  // several folders: how many, and Paperless-ngx with them
  if (folders > 1) {
    parts.push(sendsToPaperless(p) ? T('profiles.info_folders_paperless', { n: folders }) : T('profiles.info_folders', { n: folders }));
  } else if (sendsToPaperless(p)) {
    parts.push(p.destination === 'both' ? T('profiles.info_both') : T('profiles.info_paperless'));
  }
  if (sendsToWebdav(p)) parts.push(T('profiles.info_webdav'));
  if (sendsToS3(p)) parts.push(T('profiles.info_s3'));
  if (p.ask_targets) parts.push(T('profiles.info_ask'));
  return parts.join(' \u00b7 ');
}
// PDFs only: JPEGs always go into the folder
function sendsToPaperless(p) {
  if (!p || p.format === 'jpeg') return false;
  if (Array.isArray(p.targets) && p.targets.length) return p.targets.some((t) => t.kind === 'paperless');
  return p.destination === 'paperless' || p.destination === 'both';
}

function sendsToWebdav(p) { return !!p && Array.isArray(p.targets) && p.targets.some((t) => t.kind === 'webdav'); }
function sendsToS3(p) { return !!p && Array.isArray(p.targets) && p.targets.some((t) => t.kind === 's3'); }

// ---------- targets: where a profile saves ----------

// A profile's targets; a profile of an older version knows only its folder and destination.
function targetsOf(p) {
  if (Array.isArray(p.targets) && p.targets.length) return p.targets;
  const folder = { kind: 'folder', path: p.folder || '' };
  if (p.destination === 'paperless') return [{ kind: 'paperless' }];
  if (p.destination === 'both') return [folder, { kind: 'paperless' }];
  return [folder];
}
function targetFolders(p) { return targetsOf(p).filter((t) => t.kind === 'folder').map((t) => t.path); }
// where a profile saves, as `targets_text` in Rust says it: folders by name, Paperless-ngx
function targetsText(p) {
  let list = targetsOf(p);
  if (p.format === 'jpeg') {
    list = list.filter((t) => t.kind !== 'paperless');
    if (!list.length) list = [{ kind: 'folder', path: p.folder || '' }];
  }
  return list.map(targetName).join(', ');
}
// The mirror older versions read, from the targets (as `Profile::fix_targets` in Rust): the main
// folder (kept without one, for PDFs Paperless-ngx did not take) and folder, Paperless or both.
function withMirror(p) {
  const folders = p.targets.filter((t) => t.kind === 'folder');
  const paperless = p.targets.some((t) => t.kind === 'paperless');
  return {
    ...p,
    folder: folders.length ? folders[0].path : p.folder,
    destination: !paperless ? 'folder' : folders.length ? 'both' : 'paperless',
  };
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

// Closing the window ends it (and its webview): Lectoscan keeps the document so that reopening
// shows the same pages, order, turns, name and folder. Off until the earlier document is back.
let docRestored = false;
let lastDoc = '';
let keeping = Promise.resolve();   // one after the other: the last one counts

function stashDoc() {
  if (!docRestored) return;
  const doc = JSON.stringify({
    pages: ui.pages, sel: ui.sel, dropped: ui.dropped, folder: ui.folder,
    name: $('name').value, nameTouched: ui.nameTouched,
  });
  if (doc === lastDoc) return;
  lastDoc = doc;
  invoke('main_stash', { doc: JSON.parse(doc) }).catch(() => {});
  if (!ui.pages.length) return;
  // and on the disk, for the case that Lectoscan ends before they are saved
  const gone = goneSet();
  const edits = {
    pages: ui.pages.map((p) => ({ id: p.id, turn: rot(p.rot), keep: !gone.has(p.id) })),
    away: [...ui.dropped],
  };
  keeping = keeping.then(() => invoke('keep_edits', edits)).catch(() => {});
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

// The profile's waiting time before a scan: { n: seconds left }, null while none counts down.
function waitingFor(c) { return c.waiting && !c.scanning ? { n: c.waiting.left } : null; }

// The running scan was cancelled and ends soon (asked here, or the app says so).
function cancelling(c) { return !!(c.scanning && c.cancel && (c.cancel.asked || c.cancel.id === ui.cancelled)); }

// What is said then. A scan that only waits for another sheet is finished, not cancelled.
function endingText(c) { return c.cancel.finish ? T('scan.finishing') : c.cancel.runs_out ? T('scan.runs_out') : T('scan.cancelling'); }
function between(c) { return !!(c.scanning && c.cancel && c.cancel.finish); }

function cancelScan() {
  const c = ui.conn;
  if (waitingFor(c)) { invoke('scan_wait', { start: false }).catch(() => {}); return; }
  if (!c.cancel || cancelling(c)) return;
  ui.cancelled = c.cancel.id;
  render();
  invoke('scan_cancel', { id: c.cancel.id }).catch(() => { ui.cancelled = 0; render(); });
}

function renderStatus() {
  const c = ui.conn;
  const wait = waitingFor(c);
  const scanning = c.scanning || ui.busy || !!wait;
  const SHORT = {
    connected: c.device && c.device.usb ? T('status_short.connected_usb') : T('status_short.connected'), searching: T('status_short.searching'),
    not_paired: T('status_short.not_paired'), not_selected: T('status_short.not_selected'),
    busy: T('status_short.busy'), not_found: T('status_short.not_found'), failed: T('status_short.failed'),
    profile_missing: T('status_short.profile_missing'),
  };
  const prep = preparing(c);
  const ending = ui.fixing === 'ssh' || c.ending;
  $('statusText').textContent = ending ? T('usb.reconnecting') : wait ? T('scan.waiting', wait)
    : cancelling(c) ? endingText(c)
    : between(c) ? T('scan.between')
    : prep ? T('status.preparing', prep)
    : scanning ? T('status.scanning')
    : c.saving ? (ui.settings && ui.settings.ocr ? T('status_short.reading_text') : T('status_short.saving'))
    : SHORT[c.state] || c.text;
  $('statusText').title = ending ? T('usb.reconnecting') : c.text;
  $('dot').style.background = ending || scanning || c.saving ? 'var(--accent)'
    : c.state === 'connected' ? 'var(--ok)'
    : c.state === 'searching' ? 'var(--dim)' : 'var(--bad)';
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
    // the automatic profile's line is long: a short one in the bar, the full one as tooltip
    b.querySelector('small').textContent = p.automatic ? T('profiles.bar_automatic') : profileInfo(p);
    b.title = p.automatic ? profileInfo(p) : p.name;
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
    // where the chosen profile saves
    const to = document.createElement('span');
    to.className = 'to';
    const shown = () => {
      const p = profiles.find(([id]) => id === sel.value);
      to.textContent = T('quick.target', { targets: p ? p[2] : d.targets });
    };
    shown();
    sel.onchange = () => { choose(d, sel.value); shown(); };
    row.append(text, sel, to);
    box.append(row);
  });
  box.hidden = !docs.length;
}

// The hints about page `p`: its own (see page_marks) and, when it stays in, a blank one.
function hintsOf(p, gone) {
  return marks ? marks.of(p, !gone.has(p.id)) : [];
}

// "Check marked pages": shown when a page has a hint; on, the strip shows only those.
function renderStripBar(gone) {
  const n = ui.pages.filter((p) => hintsOf(p, gone).length).length;
  if (!n) ui.onlyMarked = false;
  $('stripBar').hidden = !n || !ui.pages.length;
  $('checkMarked').textContent = ui.onlyMarked ? T('mark.all') : T('mark.check', { n });
  $('checkMarked').setAttribute('aria-pressed', String(ui.onlyMarked));
}

function toggleMarked() {
  const gone = goneSet();
  ui.onlyMarked = !ui.onlyMarked;
  if (ui.onlyMarked && !hintsOf(ui.pages[ui.sel] || {}, gone).length) {
    const first = ui.pages.findIndex((p) => hintsOf(p, gone).length);
    if (first >= 0) { ui.sel = first; ui.marked.clear(); }
  }
  render();
}

function renderStrip(gone) {
  const strip = $('strip');
  strip.replaceChildren();
  const cuts = cutSet(gone);
  let n = 0;
  ui.pages.forEach((p, i) => {
    const out = gone.has(p.id);
    if (!out) n++;
    const hints = hintsOf(p, gone);
    // "Check marked pages": the others wait (their numbers stay)
    if (ui.onlyMarked && !hints.length) return;
    const b = document.createElement('button');
    b.type = 'button';
    const marked = ui.marked.has(p.id);
    b.className = 'thumb' + (i === ui.sel ? ' on' : '') + (marked ? ' mark' : '') + (out ? ' gone' : '') + (cuts.has(p.id) ? ' cut' : '');
    const why = hints.map((h) => h.text).join('\n');
    b.title = (why ? why + '\n' : '') + (cuts.has(p.id) ? T('strip.new_document') + '\n' + T('strip.hint') : T('strip.hint'));
    b.setAttribute('aria-pressed', String(marked));
    b.draggable = true;
    b.setAttribute('aria-label', (out ? T('strip.show_gone') : T('strip.show_page', { n }))
      + (hints.length ? '. ' + hints.map((h) => h.text).join('. ') : ''));
    const paper = document.createElement('span');
    paper.className = 'paper';
    if (hints.length) {
      const flag = document.createElement('span');
      flag.className = 'flag';
      flag.setAttribute('aria-hidden', 'true');
      flag.textContent = '!';
      paper.append(flag);
    }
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
    b.onclick = (e) => {
      // Ctrl+click (on a Mac Command+click, or Shift) adds a page to the one selected, for joining
      if (e.ctrlKey || e.metaKey || e.shiftKey) { toggleMark(i); return; }
      ui.sel = i;
      ui.marked.clear();
      render();
    };
    b.ondblclick = () => openViewer(i);
    b.onkeydown = (e) => {
      if ((e.key === ' ' || e.key === 'Enter') && (e.ctrlKey || e.metaKey)) { e.preventDefault(); toggleMark(i); }
    };
    b.ondragstart = (e) => { e.dataTransfer.setData('text/plain', String(i)); };
    b.ondragover = (e) => { e.preventDefault(); b.classList.add('drop'); };
    b.ondragleave = () => b.classList.remove('drop');
    b.ondrop = (e) => {
      e.preventDefault();
      const from = Number(e.dataTransfer.getData('text/plain'));
      if (Number.isInteger(from) && from !== i && ui.pages[from]) dropPage(from, i);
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
  const wait = waitingFor(c);
  const scanning = c.scanning || ui.busy || !!wait;
  const has = ui.pages.length > 0;
  const gone = goneSet();
  const kept = ui.pages.length - gone.size;
  refreshParts(gone);
  refreshAutoDocs(gone);
  refreshReview();
  if (marks) marks.load(ui.pages.map((p) => p.id));

  for (const v of ['viewMain', 'viewSettings', 'viewSetup', 'viewRecent']) $(v).hidden = true;
  $({ main: 'viewMain', settings: 'viewSettings', setup: 'viewSetup', recent: 'viewRecent' }[ui.view]).hidden = false;
  $('app').dataset.view = ui.view;
  for (const [id, view] of [['toMain', 'main'], ['toRecent', 'recent'], ['toSettings', 'settings']]) {
    if (ui.view === view) $(id).setAttribute('aria-current', 'page');
    else $(id).removeAttribute('aria-current');
  }
  $('stage').classList.toggle('pages', has);

  // centre area: exactly one of these
  const offline = !scanning && !has && !ui.saved && c.state !== 'connected';
  $('msgOffline').hidden = !offline;
  const program = c.rival && c.rival_program;
  const ssh = (c.state === 'busy' || c.state === 'not_selected') && c.scansnap_home;
  const ending = ui.fixing === 'ssh' || c.ending;
  $('emptyText').textContent = T(ending ? 'usb.reconnecting' : 'empty.text');
  for (const id of ['endRival', 'endSsh']) {
    const button = $(id);
    button.hidden = scanning || !(program || (id === 'endSsh' && ssh));
    button.disabled = !!ui.fixing || !!c.ending;
    button.textContent = program
      ? (ending ? T('usb.quitting', { program }) : T('usb.quit', { program }))
      : (ending ? T('offline.ending_ssh') : T('offline.end_ssh'));
  }
  const fixError = ui.fixError || (!ending && (program || ssh) && c.quit_error) || '';
  $('emptyError').hidden = !fixError;
  $('emptyError').textContent = fixError;
  if (offline) {
    const usb = !!(c.rival || c.usb_restart);
    $('offlineIcon').classList.toggle('ic-wifi', !usb);
    $('offlineIcon').classList.toggle('ic-page', usb);
    // ScanSnap Home holding the scanner and a missing profile can be fixed from here; another
    // user selected on the panel (not_selected) only at the scanner
    const prof = c.state === 'profile_missing';
    $('offlineTitle').textContent = ending ? T('usb.reconnecting')
      : c.state === 'searching' ? T('offline.searching')
      : c.state === 'not_selected' ? T('offline.not_selected')
      : c.state === 'busy' ? T('offline.busy')
      : prof ? T('offline.profile_missing') : T('offline.not_found');
    const detail = c.state === 'searching' ? ''
      : ssh ? (c.state === 'not_selected' ? T('offline.ssh_selected_text') : T('offline.ssh_text'))
      : prof ? T('offline.profile_text')
      : c.text || '';
    $('offlineText').textContent = c.rival && !detail.includes(c.rival)
      ? [c.rival, detail].filter(Boolean).join(' ') : detail;
    $('rewriteProfile').hidden = !prof && ui.fixing !== 'profile';
    $('rewriteProfile').disabled = !!ui.fixing;
    $('rewriteProfile').textContent = ui.fixing === 'profile' ? T('offline.writing_profile') : T('offline.rewrite_profile');
    $('retry').hidden = c.state === 'searching';
    $('retry').disabled = !!ui.fixing || !!c.ending;
    const error = [fixError, c.usb_restart && !c.rival && !ending ? T('usb.restart') : ''].filter(Boolean).join(' ');
    $('offlineError').hidden = !error;
    $('offlineError').textContent = error;
  }
  $('scanning').hidden = !(scanning && !has);
  const prep = preparing(c);
  $('sweep').hidden = !!wait;
  $('scanningText').textContent = ending ? T('usb.reconnecting') : wait ? T('scan.waiting', wait) : cancelling(c) ? endingText(c) : between(c) ? T('scan.between') : prep ? T('scan.preparing', prep) : T('scan.running');
  // another program at the scanner: said at once, the scan may only fail after a long wait
  for (const id of ['emptyRival', 'scanningRival']) {
    $(id).hidden = !c.rival;
    $(id).textContent = c.rival || '';
  }
  $('preview').hidden = !has;
  $('msgSaved').hidden = !(ui.saved && !has && !scanning);
  if (ui.saved) {
    const r = ui.saved;
    const several = r.documents > 1;
    const copies = r.copies || [];
    $('savedTitle').textContent = r.waiting ? T('saved.waiting_title') : r.missed ? T('saved.partly_title') : r.failed ? T('saved.not_sent_title')
      : r.sent ? T('saved.paperless_title')
      : r.uploaded ? T('saved.webdav_title')
      : several ? T('saved.documents', { n: r.documents }) : T('saved.title');
    // a split scan: every file, one per line; then the copies in the other folders
    $('savedPath').textContent = (several ? (r.paths || []).join('\n') : r.path || '')
      + (copies.length ? '\n' + T('saved.also') + '\n' + copies.join('\n') : '');
    $('savedPath').classList.toggle('lines-pre', several || copies.length > 0);
    $('savedPath').hidden = !r.path;
    $('savedNote').textContent = r.note || '';
    $('savedNote').hidden = !r.note;
    $('savedNote').classList.toggle('err', !!r.failed);
    $('openPdf').hidden = !r.path || several;
    $('openDir').hidden = !r.path;
    renderSavedAfter(r);
  }
  const dest = activeProfile();
  const hints = [];
  if (sendsToPaperless(dest)) hints.push(dest.destination === 'both' ? T('file.to_both') : T('file.to_paperless'));
  if (sendsToWebdav(dest)) hints.push(targetFolders(dest).length ? T('file.to_webdav_too') : T('file.to_webdav'));
  if (sendsToS3(dest)) hints.push(targetFolders(dest).length ? T('file.to_s3_too') : T('file.to_s3'));
  // the profile's other folders get a copy
  const copies = dest ? targetFolders(dest).slice(1) : [];
  if (copies.length) hints.push(T('file.copies', { folders: copies.map(shortFolder).join(', ') }));
  $('destHint').hidden = !hints.length;
  $('destHint').textContent = hints.join('\n');
  $('msgEmpty').hidden = !(!offline && !scanning && !has && !ui.saved);
  renderUpdate();
  renderDevice();
  // the screen for a scanner that is away says the same already
  $('banner').hidden = !ui.banner || (offline && ui.banner === $('offlineText').textContent);
  $('bannerText').textContent = ui.banner;
  // continue scanning: the pages here wait for more paper (Scan adds them, Finish saves)
  $('collectBar').hidden = !(ui.conn && ui.conn.collect === 'main' && has && !scanning);
  $('collectFinish').disabled = ui.saving;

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
    // a blank page: keep it after all, or leave it out again (no room taken while hidden, so the
    // row stays on one line)
    const canKeep = p.blank && ui.settings && ui.settings.drop_blank && (gone.has(p.id) || p.keep);
    $('keepBlank').hidden = !canKeep;
    $('keepBlank').disabled = !canKeep;
    $('keepBlank').textContent = p.keep ? T('page.drop') : T('page.keep');
    $('mvLeft').disabled = ui.sel === 0;
    $('mvRight').disabled = ui.sel === ui.pages.length - 1;
  }
  $('undo').hidden = !ui.undo.length;
  $('undo').disabled = !ui.undo.length || ui.editing;
  for (const id of [...ui.marked]) if (!ui.pages.some((p) => p.id === id)) ui.marked.delete(id);
  renderEditTools(gone);
  renderViewer();

  $('strip').hidden = !has;
  renderStripBar(gone);
  if (has) renderStrip(gone);
  if (review) review.draw();
  renderProfiles();

  const scanBtn = $('scanBtn');
  // a page from the glass: the next one is laid on by hand
  const more = ui.conn && ui.conn.glass ? T('scan.next_page') : T('scan.add');
  scanBtn.textContent = wait ? T('scan.now') : cancelling(c) ? T('scan.running') : scanning ? T('scan.running') : has ? more : T('scan.start');
  scanBtn.disabled = !wait && (scanning || ending || c.state === 'not_paired');
  $('scanCancel').hidden = !wait && !(c.scanning && c.cancel);
  $('scanCancel').disabled = cancelling(c);
  $('scanCancel').textContent = !wait && between(c) ? T('collect.finish') : T('common.cancel');
  const backs = has && !wait && !scanning && !!ui.fronts && !!(ui.conn && ui.conn.one_side) && !!(ui.settings && ui.settings.duplex);
  $('backs').hidden = !backs;

  renderFolders();
  // the automatic profile: each document goes where its own profile says, named by its pattern
  const auto = isAutomatic();
  for (const id of ['name', 'folder', 'ocrMain', 'mainCrop']) $(id).closest('label').hidden = auto;
  // a profile that asks where to save: its targets to tick instead of the folder
  const asks = asksTargets();
  if (asks) $('folder').closest('label').hidden = true;
  $('targetBox').hidden = !asks;
  refreshOffer();
  if (asks) drawTargets();
  const profiles = ((ui.settings && ui.settings.profiles) || []).filter((q) => !q.automatic).map((q) => [q.id, q.name, targetsText(q)]);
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

// The file panel is longer than the window: its Save button gets a background of its own.
function fileFade() {
  const box = $('file');
  box.classList.toggle('long', box.scrollHeight > box.clientHeight + 1);
}

// The settings show one group of cards at a time.
function showTab(tab) {
  ui.tab = tab;
  for (const b of $('tabs').children) {
    const on = b.dataset.tab === tab;
    b.setAttribute('aria-selected', String(on));
    b.tabIndex = on ? 0 : -1;
    if (on) $('settingsGrid').setAttribute('aria-labelledby', b.id);
  }
  for (const c of $('settingsGrid').children) c.hidden = c.dataset.tab !== tab || c.dataset.off === 'yes';
  $('settingsGrid').parentElement.scrollTop = 0;
}

// Hand the saved files on (after.js): drawn once per save, so a question or an error stays
// while the window renders; asks about printing at once when the profile prints after saving.
function renderSavedAfter(r) {
  if (ui.afterFor === r) return;
  ui.afterFor = r;
  const files = r.files || [];
  ui.after = null;
  $('savedAfter').hidden = true;
  if (!files.length) return;
  ui.after = drawAfter($('savedAfter'), r.pages, (action) => invoke('after_run', { action, files, profile: r.profile, fileProfiles: r.file_profiles }),
    { askPrint: r.print && {
      pages: r.print_pages || r.pages,
      run: () => invoke('after_run', { action: 'print', files: r.print_files || files, profile: r.profile }),
    } });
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

// ---------- targets to tick, when the profile asks where to save ----------

// Asks for the targets to tick with the active profile, when they may have changed (another
// profile, its targets, the choice made last, the extra folders). The ticks stay while the
// profile does.
function refreshOffer() {
  const p = activeProfile();
  const s = ui.settings;
  const key = JSON.stringify([p && p.id, p && p.ask_targets, p && p.targets, p && p.last_targets, p && p.format,
    p && p.paperless_url, p && p.webdav_url, p && p.s3 && p.s3.bucket, s && s.favorite_folders, I18N.lang]);
  if (key === ui.offer.key) return;
  const id = (p && p.id) || '';
  if (id !== ui.offer.id) { ui.picked = new Map(); ui.extraTargets = []; }
  ui.offer = { key, id, list: [] };
  if (!asksTargets()) return;
  invoke('target_choices').then((list) => {
    if (ui.offer.key !== key) return;
    ui.offer.list = list;
    render();
  }, () => {});
}

// Draws the checkboxes; a tick changed by keyboard keeps its focus.
function drawTargets() {
  const el = document.activeElement;
  const focused = el && el.closest('#targetList') ? el.id : '';
  ui.ticked = renderTargetList($('targetList'), ui.offer.list, ui.picked, ui.extraTargets, render);
  if (focused && $(focused)) $(focused).focus();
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

// the backs of a stack, scanned after its fronts on a feeder that reads one side
async function sortBacksIn(fronts, backs, cancelled) {
  const order = await invoke('pair_backs', { fronts, backs }).catch(() => null);
  if (!order) {
    // after a cancelled scan the numbers differ as a matter of course
    if (!cancelled) ui.banner = T('scan.backs_differ', { fronts: fronts.length, backs: backs.length });
    return;
  }
  const at = ui.pages.findIndex((p) => p.id === fronts[0]);
  const pages = new Map(ui.pages.map((p) => [p.id, p]));
  const moved = new Set(order);
  const rest = ui.pages.filter((p) => !moved.has(p.id));
  const before = ui.pages.slice(0, at).filter((p) => !moved.has(p.id)).length;
  rest.splice(before, 0, ...order.map((id) => pages.get(id)));
  ui.pages = rest;
}

function addPages(result) {
  const wasEmpty = ui.pages.length === 0;
  const got = (result.pages || []).map((p) => p.id);
  const fronts = ui.backs;
  ui.backs = null;
  // cancelled before the first page: the backs can still come
  if (got.length || !result.cancelled) ui.fronts = got.length && !fronts ? got : null;
  if (result.pages && result.pages.length) {
    if (wasEmpty) ui.saved = null;
    // the scan suggests a turn when the text lies upside down or sideways
    for (const p of result.pages) ui.pages.push({ id: p.id, rot: p.rotate || 0, blank: !!p.blank || p.keep === false, keep: !!p.keep });
    if (wasEmpty) { ui.sel = 0; ui.undo = []; refreshName(false).then(render); }
  }
  ui.banner = result.error || '';
  render();
  if (fronts && got.length) sortBacksIn(fronts, got, result.cancelled).then(render);
}

// the stack was turned over: its backs go behind the fronts of the last scan
function scanBacks() {
  const held = new Set(ui.pages.map((p) => p.id));
  if (!ui.fronts || !ui.fronts.every((id) => held.has(id))) return;
  ui.backs = ui.fronts;
  doScan();
}

async function doScan() {
  // pressed again during the wait before a scan: it starts at once
  if (waitingFor(ui.conn)) { invoke('scan_wait', { start: true }).catch(() => {}); return; }
  if (ui.busy || ui.conn.scanning || ui.conn.ending || ui.fixing === 'ssh') return;
  ui.fixError = '';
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
  // a field typed into just now goes into the name and the files first
  if (review && !ui.saving) await review.settle();
  const name = $('name').value.trim();
  const gone = goneSet();
  const kept = ui.pages.filter((p) => !gone.has(p.id));
  // the automatic profile names each document by its own profile's pattern
  if (!kept.length || (!name && !isAutomatic()) || ui.saving) return;
  const asks = asksTargets();
  if (asks && !ui.ticked.length) {
    $('saveError').textContent = T('targets.none');
    $('saveError').hidden = false;
    return;
  }
  // the next stack may arrive meanwhile: only what is there now is done with afterwards
  const all = new Set(ui.pages.map((p) => p.id).concat(ui.dropped));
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
      targets: asks ? ui.ticked : null,
      leftOut: [...all].filter((id) => !kept.some((p) => p.id === id)),
    });
    if (r.error) {
      // a split scan: the documents before the failed one are saved, the rest stays here
      const done = new Set(r.done);
      ui.pages = ui.pages.filter((p) => !done.has(p.id));
      ui.undo = [];
      ui.sel = 0;
      throw r.error;
    }
    const saved = r.saved;
    ui.pages = ui.pages.filter((p) => !all.has(p.id));
    ui.dropped = ui.dropped.filter((id) => !all.has(id));
    const more = ui.pages.length > 0;
    ui.undo = []; ui.sel = 0; ui.marked.clear(); ui.choices = {};
    if (!more) ui.banner = '';
    // the choice is remembered: the next document starts from it
    ui.picked = new Map(); ui.extraTargets = [];
    ui.saved = more ? null : saved;
    // a document collected with "Continue scanning" is complete
    if (!more) invoke('collect_end').catch(() => {});
    // the folder of the file saved (the first one ticked, or the main folder when it failed)
    ui.savedFolder = saved.path ? saved.path.replace(/[\\/][^\\/]*$/, '') : targetFolder();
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
  if (ui.saved) renderSavedAfter(ui.saved);
  showAfterFailed();
  render();
}

// An action after saving that failed can be faster than the answer about the saved document: it is
// said there, or above the pages when more of them wait.
function showAfterFailed() {
  const text = ui.afterFailed;
  ui.afterFailed = null;
  if (!text) return;
  if (ui.saved && ui.after) ui.after.fail(text);
  else ui.banner = text;
}

// ---------- page editor: join, split, add from files, move between documents ----------

// The chosen pages in strip order: the selected one and those added with Ctrl+click.
function chosenPages() {
  return ui.pages.filter((p, i) => i === ui.sel || ui.marked.has(p.id));
}

function toggleMark(i) {
  const p = ui.pages[i];
  if (!p || i === ui.sel) return;
  if (ui.marked.has(p.id)) ui.marked.delete(p.id);
  else ui.marked.add(p.id);
  render();
}

// Runs an edit that asks the app (a moment per page): the tools wait, a failure shows below them.
async function editRun(work) {
  if (ui.editing) return;
  ui.editing = true;
  ui.editError = '';
  render();
  try {
    await work();
  } catch (e) {
    ui.editError = errText(e);
  } finally {
    ui.editing = false;
    render();
  }
}

async function joinPages(sideBySide) {
  const chosen = chosenPages();
  if (chosen.length !== 2) return;
  const [a, b] = chosen;
  await editRun(async () => {
    const info = await invoke('page_join', { first: [a.id, rot(a.rot)], second: [b.id, rot(b.rot)], sideBySide });
    remember();
    // the pages as they were: "Split again" brings them back
    const joined = { id: info.id, rot: 0, blank: !!info.blank, keep: false, joined: [{ ...a }, { ...b }] };
    ui.pages.splice(ui.pages.indexOf(a), 1, joined);
    ui.pages.splice(ui.pages.indexOf(b), 1);
    ui.dropped.push(info.id, a.id, b.id);
    ui.sel = ui.pages.indexOf(joined);
    ui.marked.clear();
  });
}

function splitPage() {
  const p = ui.pages[ui.sel];
  if (!p || !p.joined) return;
  remember();
  ui.pages.splice(ui.sel, 1, ...p.joined.map((q) => ({ ...q })));
  ui.marked.clear();
  render();
}

// Pages from image and PDF files, put after the chosen page (into its document).
async function addFiles() {
  if (ui.editing) return;
  let files;
  try {
    // file dialogs cannot be clicked headless: the test driver sets the paths (fake builds only)
    files = await invoke('pick_page_files', { paths: window.__lectoTestPaths || null });
  } catch (e) {
    ui.editError = errText(e);
    render();
    return;
  }
  if (!files || !files.length) return;
  await editRun(async () => {
    const at = ui.pages.length ? ui.sel : -1;
    const like = at >= 0 ? ui.pages[at].id : null;
    const added = await invoke('pages_add', { files, like });
    if (!added.length) return;
    const wasEmpty = ui.pages.length === 0;
    remember();
    ui.pages.splice(at + 1, 0, ...added.map((p) => ({ id: p.id, rot: 0, blank: !!p.blank, keep: false })));
    for (const p of added) ui.dropped.push(p.id);
    ui.sel = at + 1;
    ui.marked.clear();
    if (wasEmpty) {
      ui.saved = null;
      ui.undo = [];
      await refreshName(false);
    }
  });
}

// Whether pages can move between the documents of a split scan: the documents follow separator
// sheets, the text or sheets (a page takes over its new document's); counted pages only reorder.
function movesBetweenDocs() {
  const p = activeProfile();
  return !!p && p.format !== 'jpeg' && ['separator', 'content', 'sheet'].includes(p.split);
}

// The documents saving makes, as lists of page ids (pages left out belong to none).
function documents(gone) {
  if (isAutomatic()) return ui.autoDocs.docs.map((d) => d.pages);
  const sizes = ui.parts.sizes;
  if (sizes.length < 2) return [];
  const kept = ui.pages.filter((p) => !gone.has(p.id));
  const out = [];
  let at = 0;
  for (const n of sizes) {
    out.push(kept.slice(at, at + n).map((p) => p.id));
    at += n;
  }
  return out;
}
const docOf = (docs, id) => docs.findIndex((d) => d.includes(id));

// Moves the page `p` into the document of the page `likeId`, right after it (`after`) or before.
async function moveBetween(p, likeId, after) {
  await editRun(async () => {
    const info = await invoke('page_move', { id: p.id, like: likeId });
    remember();
    ui.pages.splice(ui.pages.indexOf(p), 1);
    const moved = { ...p, id: info.id };
    const at = ui.pages.findIndex((q) => q.id === likeId);
    ui.pages.splice(after ? at + 1 : at, 0, moved);
    ui.dropped.push(p.id, info.id);
    ui.sel = ui.pages.indexOf(moved);
    ui.marked.clear();
  });
}

// "Move to document …": to the end of document number `target` (from 0).
function moveToDoc(target) {
  const docs = documents(goneSet());
  const p = ui.pages[ui.sel];
  if (!p || !docs[target] || docOf(docs, p.id) === target) return;
  moveBetween(p, docs[target][docs[target].length - 1], true);
}

// Dropped in the strip: into another document of a split scan, or just to another place.
function dropPage(from, to) {
  const docs = movesBetweenDocs() ? documents(goneSet()) : [];
  const a = ui.pages[from], b = ui.pages[to];
  const da = docOf(docs, a.id), db = docOf(docs, b.id);
  if (da >= 0 && db >= 0 && da !== db) moveBetween(a, b.id, from < to);
  else movePage(from, to);
}

function renderEditTools(gone) {
  const has = ui.pages.length > 0;
  const p = ui.pages[ui.sel];
  const two = chosenPages().length === 2;
  $('joinSide').hidden = !two;
  $('joinStack').hidden = !two;
  $('splitPage').hidden = !(p && p.joined);
  for (const id of ['viewPage', 'addPages', 'joinSide', 'joinStack', 'splitPage', 'moveTo']) $(id).disabled = ui.editing;
  $('viewPage').disabled = ui.editing || !has;
  $('addFirst').disabled = ui.editing;
  const docs = movesBetweenDocs() ? documents(gone) : [];
  const from = p ? docOf(docs, p.id) : -1;
  const box = $('moveTo');
  box.hidden = !(docs.length > 1 && from >= 0);
  if (!box.hidden && document.activeElement !== box) {
    const first = document.createElement('option');
    first.value = '';
    first.textContent = T('page.move_to');
    const options = [first];
    docs.forEach((d, i) => {
      if (i === from) return;
      const o = document.createElement('option');
      o.value = String(i);
      o.textContent = T('page.move_doc', { n: i + 1 });
      options.push(o);
    });
    box.replaceChildren(...options);
    box.value = '';
  }
  $('editError').hidden = !ui.editError;
  $('editError').textContent = ui.editError;
}

// ---------- large view and frame editor ----------

const viewer = {
  open: false,
  id: null,         // the page shown
  zoom: 1,          // image pixels to screen pixels
  fit: 1,           // the zoom that fits the page
  x: 0, y: 0,       // the page's middle relative to the stage's middle
  pointers: new Map(),
  pinch: null,      // { dist, zoom } while two fingers zoom
  crop: null,       // the frame editor's state while it is open
  busy: false,
  back: null,       // where the focus returns to
};

function openViewer(i) {
  if (!ui.pages.length) return;
  if (Number.isInteger(i)) ui.sel = i;
  viewer.open = true;
  viewer.back = document.activeElement;
  $('viewer').hidden = false;
  $('vError').hidden = true;
  showViewerPage(true);
  render();
  $('vClose').focus();
}

function closeViewer() {
  if (viewer.crop) closeCrop();
  viewer.open = false;
  viewer.id = null;
  $('viewer').hidden = true;
  render();
  if (viewer.back && viewer.back.isConnected) viewer.back.focus();
}

// Shows the selected page (from the start, fitted, when `reset` or another page).
function showViewerPage(reset) {
  const p = ui.pages[ui.sel];
  if (!p) { closeViewer(); return; }
  const img = $('vImg');
  if (viewer.id !== p.id) {
    viewer.id = p.id;
    reset = true;
    img.removeAttribute('style');
    img.src = pageUrl(p.id);
  }
  if (reset) fitViewer();
  renderViewer();
}

function viewerSize() {
  const img = $('vImg');
  const p = ui.pages[ui.sel];
  const side = p && rot(p.rot) % 180 !== 0;
  return side ? [img.naturalHeight, img.naturalWidth] : [img.naturalWidth, img.naturalHeight];
}

function fitViewer() {
  const [w, h] = viewerSize();
  const st = $('vStage');
  if (!w || !h) return;
  viewer.fit = Math.min((st.clientWidth - 32) / w, (st.clientHeight - 32) / h);
  viewer.zoom = viewer.fit;
  viewer.x = 0;
  viewer.y = 0;
  applyView();
}

function applyView() {
  const img = $('vImg');
  const p = ui.pages[ui.sel];
  if (!img.naturalWidth || !p) return;
  img.style.width = img.naturalWidth + 'px';
  img.style.height = img.naturalHeight + 'px';
  img.style.transform = `translate(-50%, -50%) translate(${viewer.x}px, ${viewer.y}px) rotate(${rot(p.rot)}deg) scale(${viewer.zoom})`;
}

// Zooms by `factor` keeping the point (`cx`, `cy`) (from the stage's middle) in place.
function zoomAt(factor, cx, cy) {
  const z = Math.min(Math.max(viewer.zoom * factor, Math.min(viewer.fit, 1) / 4), 8);
  const f = z / viewer.zoom;
  viewer.x = cx - (cx - viewer.x) * f;
  viewer.y = cy - (cy - viewer.y) * f;
  viewer.zoom = z;
  applyView();
}

function stagePoint(e) {
  const r = $('vStage').getBoundingClientRect();
  return [e.clientX - r.left, e.clientY - r.top];
}

// The pages the large view steps through: those that go into the file. Left-out blank pages
// are skipped; one opened from the strip is still shown, named as left out.
function viewerKept() {
  const gone = goneSet();
  return ui.pages.map((p, i) => i).filter((i) => !gone.has(ui.pages[i].id));
}

// The page of the file before (d < 0) or after (d > 0) the one shown; -1 when there is none.
function viewerNeighbour(d) {
  const kept = viewerKept();
  if (d < 0) return kept.filter((i) => i < ui.sel).pop() ?? -1;
  return kept.find((i) => i > ui.sel) ?? -1;
}

function viewerStep(d) {
  const i = viewerNeighbour(d);
  if (viewer.crop || i < 0) return;
  ui.sel = i;
  showViewerPage(true);
  render();
}

function renderViewer() {
  if (!viewer.open) return;
  const p = ui.pages[ui.sel];
  if (!p) { closeViewer(); return; }
  // the page changed under the view (undone, joined, removed): show the one selected now
  if (!viewer.crop && viewer.id !== p.id) showViewerPage(true);
  // numbered as in the file: left-out blank pages do not count
  const kept = viewerKept();
  const at = kept.indexOf(ui.sel);
  $('vPage').textContent = at >= 0 ? T('viewer.page', { n: at + 1, total: kept.length }) : T('viewer.page_gone');
  $('vPrev').disabled = viewerNeighbour(-1) < 0 || !!viewer.crop;
  $('vNext').disabled = viewerNeighbour(1) < 0 || !!viewer.crop;
  $('vCrop').disabled = viewer.busy || ui.editing;
  const crop = !!viewer.crop;
  $('vTools').hidden = crop;
  $('cTools').hidden = !crop;
  $('vImg').hidden = crop;
  $('cCanvas').hidden = !crop;
  $('cHandles').hidden = !crop;
  $('vStage').classList.toggle('crop', crop);
  for (const id of ['cAuto', 'cOriginal', 'cApply', 'cAngle']) $(id).disabled = viewer.busy;
  $('vHint').textContent = viewer.busy ? T('crop.working') : crop ? T('crop.hint') : T('viewer.hint');
}

function viewerError(text) {
  $('vError').textContent = text || '';
  $('vError').hidden = !text;
}

// --- the frame editor: the page as scanned, the frame on it, turned with the slider ---

const CORNERS = () => [T('crop.corner_tl'), T('crop.corner_tr'), T('crop.corner_br'), T('crop.corner_bl')];
const EDGES = () => [T('crop.edge_top'), T('crop.edge_right'), T('crop.edge_bottom'), T('crop.edge_left')];

// (x, y) turned clockwise by `r` degrees (0, 90, 180, 270) on screen (y grows downwards).
function turn90(x, y, r) {
  if (r === 90) return [-y, x];
  if (r === 180) return [-x, -y];
  if (r === 270) return [y, -x];
  return [x, y];
}

// A point of the turned scan on the stage, and back.
function toScreen(c, [x, y]) {
  const [rx, ry] = turn90(x - c.w / 2, y - c.h / 2, c.rot);
  return [c.cx + rx * c.k, c.cy + ry * c.k];
}
function toScan(c, sx, sy) {
  const [x, y] = turn90((sx - c.cx) / c.k, (sy - c.cy) / c.k, (360 - c.rot) % 360);
  // the app takes corners up to half the page outside it
  return [Math.min(Math.max(x + c.w / 2, -0.45 * c.w), 1.45 * c.w), Math.min(Math.max(y + c.h / 2, -0.45 * c.h), 1.45 * c.h)];
}

async function openCrop() {
  const p = ui.pages[ui.sel];
  if (!p || viewer.busy || ui.editing) return;
  viewer.busy = true;
  viewerError('');
  renderViewer();
  try {
    const frame = await invoke('page_frame', { id: p.id });
    const img = new Image();
    img.src = PAGE_BASE + 'raw/' + p.id;
    await img.decode();
    viewer.crop = {
      id: p.id, img, w: frame.width, h: frame.height, rot: rot(p.rot),
      angle: frame.angle, quad: frame.quad.map((q) => [q[0], q[1]]),
      autoKey: null,   // the automatic frame as loaded by "Automatic", while unchanged
      k: 1, cx: 0, cy: 0,
    };
  } catch (e) {
    viewerError(errText(e));
    return;
  } finally {
    viewer.busy = false;
  }
  buildHandles();
  $('cAngle').value = String(viewer.crop.angle);
  renderViewer();
  layoutCrop();
  $('cHandles').querySelector('.handle').focus();
}

function closeCrop() {
  viewer.crop = null;
  $('cHandles').replaceChildren();
  renderViewer();
  if (viewer.open) $('vCrop').focus();
}

function cropKey(c) { return JSON.stringify([c.angle, c.quad]); }

function changed(c) {
  c.autoKey = c.autoKey && cropKey(c) === c.autoKey ? c.autoKey : null;
  drawCrop();
}

function buildHandles() {
  const box = $('cHandles');
  const names = CORNERS(), edges = EDGES();
  const make = (kind, i, label) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'handle' + (kind === 'edge' ? ' edge' : '');
    b.dataset.kind = kind;
    b.dataset.i = String(i);
    b.setAttribute('aria-label', label);
    b.title = label;
    b.onpointerdown = (e) => {
      e.preventDefault();
      b.setPointerCapture(e.pointerId);
      b.focus();
      b.drag = stagePoint(e);
    };
    b.onpointermove = (e) => {
      if (!b.drag || !viewer.crop) return;
      const now = stagePoint(e);
      moveHandle(kind, i, b.drag, now);
      b.drag = now;
    };
    b.onpointerup = () => { b.drag = null; };
    b.onpointercancel = () => { b.drag = null; };
    b.onkeydown = (e) => {
      const step = e.shiftKey ? 10 : 1;
      const d = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
      if (!d) return;
      e.preventDefault();
      e.stopPropagation();
      const c = viewer.crop;
      const at = toScreen(c, kind === 'corner' ? c.quad[i] : mid(c.quad[i], c.quad[(i + 1) % 4]));
      moveHandle(kind, i, at, [at[0] + d[0], at[1] + d[1]]);
    };
    box.append(b);
  };
  box.replaceChildren();
  names.forEach((n, i) => make('corner', i, n));
  edges.forEach((n, i) => make('edge', i, n));
}

function mid(a, b) { return [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]; }

// Moves a corner to the pointer, or an edge (both its corners) across itself by the pointer's
// way from `from` to `to` (stage points).
function moveHandle(kind, i, from, to) {
  const c = viewer.crop;
  if (kind === 'corner') {
    const [ox, oy] = toScreen(c, c.quad[i]);
    c.quad[i] = toScan(c, ox + to[0] - from[0], oy + to[1] - from[1]);
  } else {
    const a = c.quad[i], b = c.quad[(i + 1) % 4];
    const p0 = toScan(c, from[0], from[1]), p1 = toScan(c, to[0], to[1]);
    const ex = b[0] - a[0], ey = b[1] - a[1];
    const len = Math.hypot(ex, ey) || 1;
    const nx = -ey / len, ny = ex / len;
    const d = (p1[0] - p0[0]) * nx + (p1[1] - p0[1]) * ny;
    c.quad[i] = [a[0] + d * nx, a[1] + d * ny];
    c.quad[(i + 1) % 4] = [b[0] + d * nx, b[1] + d * ny];
  }
  changed(c);
}

function layoutCrop() {
  const c = viewer.crop;
  if (!c) return;
  const st = $('vStage');
  const cw = st.clientWidth, ch = st.clientHeight;
  const side = c.rot % 180 !== 0;
  const dw = side ? c.h : c.w, dh = side ? c.w : c.h;
  // room around the page for corners dragged a little outside it
  c.k = Math.min(cw / dw, ch / dh) * 0.86;
  c.cx = cw / 2;
  c.cy = ch / 2;
  const canvas = $('cCanvas');
  const dpr = window.devicePixelRatio || 1;
  canvas.width = Math.round(cw * dpr);
  canvas.height = Math.round(ch * dpr);
  drawCrop();
}

function drawCrop() {
  const c = viewer.crop;
  if (!c) return;
  const canvas = $('cCanvas');
  const ctx = canvas.getContext('2d');
  const dpr = window.devicePixelRatio || 1;
  const cw = canvas.width / dpr, ch = canvas.height / dpr;
  // a canvas takes no CSS variables: their values in the current appearance
  const css = getComputedStyle(document.documentElement);
  const colour = (name) => css.getPropertyValue(name).trim();
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.fillStyle = colour('--viewer');
  ctx.fillRect(0, 0, cw, ch);
  // the page as scanned, turned as shown in the strip and by the slider
  ctx.save();
  ctx.translate(c.cx, c.cy);
  ctx.rotate(((c.rot + c.angle) * Math.PI) / 180);
  ctx.scale(c.k, c.k);
  ctx.drawImage(c.img, -c.w / 2, -c.h / 2, c.w, c.h);
  ctx.restore();
  const pts = c.quad.map((q) => toScreen(c, q));
  // outside the frame darker
  ctx.beginPath();
  ctx.rect(0, 0, cw, ch);
  ctx.moveTo(pts[0][0], pts[0][1]);
  for (const q of pts.slice(1)) ctx.lineTo(q[0], q[1]);
  ctx.closePath();
  ctx.fillStyle = colour('--crop-shade');
  ctx.fill('evenodd');
  // a straight grid to line the text up with
  // in the accent colour: seen on the paper and on the background around it
  ctx.strokeStyle = colour('--crop-grid');
  ctx.lineWidth = 1;
  ctx.beginPath();
  for (let x = 0.5 + (c.cx % 40); x < cw; x += 40) { ctx.moveTo(x, 0); ctx.lineTo(x, ch); }
  for (let y = 0.5 + (c.cy % 40); y < ch; y += 40) { ctx.moveTo(0, y); ctx.lineTo(cw, y); }
  ctx.stroke();
  // the frame
  ctx.strokeStyle = colour('--accent-line');
  ctx.lineWidth = 2;
  ctx.beginPath();
  ctx.moveTo(pts[0][0], pts[0][1]);
  for (const q of pts.slice(1)) ctx.lineTo(q[0], q[1]);
  ctx.closePath();
  ctx.stroke();
  for (const b of $('cHandles').children) {
    const i = Number(b.dataset.i);
    const at = b.dataset.kind === 'corner' ? pts[i] : mid(pts[i], pts[(i + 1) % 4]);
    b.style.left = at[0] + 'px';
    b.style.top = at[1] + 'px';
  }
  const deg = (Math.round(c.angle * 10) / 10).toLocaleString(I18N.lang, { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  $('cAngleOut').textContent = T('crop.degrees', { deg });
}

// "Automatic": the frame of the automatic cut, taken from the page as prepared automatically.
async function cropAuto() {
  const c = viewer.crop;
  const p = ui.pages[ui.sel];
  if (!c || !p || viewer.busy) return;
  try {
    const f = await invoke('page_frame', { id: p.orig != null ? p.orig : p.id });
    c.angle = f.angle;
    c.quad = f.quad.map((q) => [q[0], q[1]]);
    c.autoKey = cropKey(c);
  } catch (e) {
    viewerError(errText(e));
    return;
  }
  $('cAngle').value = String(c.angle);
  drawCrop();
}

function cropOriginal() {
  const c = viewer.crop;
  if (!c) return;
  c.angle = 0;
  c.quad = [[0, 0], [c.w, 0], [c.w, c.h], [0, c.h]];
  $('cAngle').value = '0';
  changed(c);
}

async function cropApply() {
  const c = viewer.crop;
  const p = ui.pages[ui.sel];
  if (!c || !p || viewer.busy || p.id !== c.id) return;
  // "Automatic" left as it was: the page as prepared automatically comes back
  if (c.autoKey && cropKey(c) === c.autoKey) {
    if (p.orig != null) {
      remember();
      p.id = p.orig;
      delete p.orig;
    }
    closeCrop();
    showViewerPage(true);
    render();
    return;
  }
  viewer.busy = true;
  viewerError('');
  renderViewer();
  try {
    const info = await invoke('page_recrop', { id: p.id, angle: c.angle, quad: c.quad });
    remember();
    ui.dropped.push(p.id, info.id);
    // the page as prepared automatically, for "Automatic"
    if (p.orig == null) p.orig = p.id;
    p.id = info.id;
    p.blank = !!info.blank;
    viewer.busy = false;
    closeCrop();
    showViewerPage(true);
  } catch (e) {
    viewerError(errText(e));
  } finally {
    viewer.busy = false;
    render();
  }
}

// The Tab key stays inside `box` (the large view, a dialog), and comes back when nothing in it has
// the focus.
function trapFocus(e, box) {
  const items = [...box.querySelectorAll('button, input, select, textarea, a[href], [tabindex]')]
    .filter((el) => !el.disabled && el.tabIndex >= 0 && el.getClientRects().length);
  if (!items.length) return;
  const first = items[0], last = items[items.length - 1];
  if (!box.contains(document.activeElement)) { e.preventDefault(); (e.shiftKey ? last : first).focus(); }
  else if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
  else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
}

// The dialogs with their buttons that close them.
const DIALOGS = [['restore', 'rsCancel'], ['sfEdit', 'sfCancel'], ['importDlg', 'imCancel'], ['profEdit', 'peCancel']];

// A key while a dialog is open: it works in the dialog only. True when one is open.
function dialogKey(e) {
  const open = DIALOGS.find(([id]) => !$(id).hidden);
  if (!open) return false;
  const box = $(open[0]);
  if (e.key === 'Tab') trapFocus(e, box);
  // with the focus in it the dialog sees the key itself
  else if (e.key === 'Escape' && !box.contains(e.target)) $(open[1]).click();
  return true;
}

function viewerKey(e) {
  if (e.key === 'Tab') { trapFocus(e, $('viewer')); return; }
  if (e.key === 'Escape') { e.preventDefault(); if (viewer.crop) closeCrop(); else closeViewer(); return; }
  if (viewer.crop || e.target.tagName === 'INPUT') return;
  if (e.key === 'ArrowLeft') viewerStep(-1);
  else if (e.key === 'ArrowRight') viewerStep(1);
  else if (e.key === '+' || e.key === '=') zoomAt(1.25, 0, 0);
  else if (e.key === '-') zoomAt(0.8, 0, 0);
  else if (e.key === '0') fitViewer();
  else if (e.key === '1') zoomAt(1 / viewer.zoom, 0, 0);
  else if (e.key === 'z' && (e.ctrlKey || e.metaKey)) $('undo').onclick();
  else return;
  e.preventDefault();
}

function wireViewer() {
  const st = $('vStage');
  $('vImg').onload = () => fitViewer();
  $('vClose').onclick = closeViewer;
  $('vPrev').onclick = () => viewerStep(-1);
  $('vNext').onclick = () => viewerStep(1);
  $('vFit').onclick = fitViewer;
  $('vActual').onclick = () => zoomAt(1 / viewer.zoom, 0, 0);
  $('vCrop').onclick = openCrop;
  $('cCancel').onclick = closeCrop;
  $('cApply').onclick = cropApply;
  $('cAuto').onclick = cropAuto;
  $('cOriginal').onclick = cropOriginal;
  $('cAngle').oninput = () => {
    if (!viewer.crop) return;
    viewer.crop.angle = Number($('cAngle').value);
    changed(viewer.crop);
  };
  // mouse wheel and touchpad pinch (a wheel with Ctrl) zoom around the pointer
  st.addEventListener('wheel', (e) => {
    if (viewer.crop) return;
    e.preventDefault();
    const [x, y] = stagePoint(e);
    zoomAt(Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0015)), x - st.clientWidth / 2, y - st.clientHeight / 2);
  }, { passive: false });
  // drag to move, two fingers to zoom
  st.addEventListener('pointerdown', (e) => {
    if (viewer.crop) return;
    st.setPointerCapture(e.pointerId);
    viewer.pointers.set(e.pointerId, stagePoint(e));
    st.classList.add('dragging');
    if (viewer.pointers.size === 2) {
      const [a, b] = [...viewer.pointers.values()];
      viewer.pinch = { dist: Math.hypot(a[0] - b[0], a[1] - b[1]), zoom: viewer.zoom };
    }
  });
  st.addEventListener('pointermove', (e) => {
    if (viewer.crop || !viewer.pointers.has(e.pointerId)) return;
    const before = viewer.pointers.get(e.pointerId);
    const now = stagePoint(e);
    viewer.pointers.set(e.pointerId, now);
    if (viewer.pointers.size === 2 && viewer.pinch) {
      const [a, b] = [...viewer.pointers.values()];
      const dist = Math.hypot(a[0] - b[0], a[1] - b[1]);
      const want = viewer.pinch.zoom * dist / (viewer.pinch.dist || 1);
      zoomAt(want / viewer.zoom, (a[0] + b[0]) / 2 - st.clientWidth / 2, (a[1] + b[1]) / 2 - st.clientHeight / 2);
    } else if (viewer.pointers.size === 1) {
      viewer.x += now[0] - before[0];
      viewer.y += now[1] - before[1];
      applyView();
    }
  });
  const up = (e) => {
    viewer.pointers.delete(e.pointerId);
    if (viewer.pointers.size < 2) viewer.pinch = null;
    if (!viewer.pointers.size) st.classList.remove('dragging');
  };
  st.addEventListener('pointerup', up);
  st.addEventListener('pointercancel', up);
  st.addEventListener('dblclick', () => { if (!viewer.crop) fitViewer(); });
  window.addEventListener('resize', () => {
    if (!viewer.open) return;
    if (viewer.crop) layoutCrop();
    else fitViewer();
  });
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
  // the settings card offers the install too, not only the bar in the main view
  const installable = !!u.version && !updated;
  $('updateInstallSettings').hidden = !installable;
  $('updateInstallSettings').disabled = ui.updateBusy;
  $('updateState').textContent = installable && ui.updateBusy ? updateBusyText(u) : ui.updateMsg;
}

// ---------- the scanner's details and the roller set ----------

// A count as the language writes it (2.008 in German, 2,008 in English).
function fmtCount(n) {
  return new Intl.NumberFormat({ de: 'de-DE', fr: 'fr-FR', es: 'es-ES', it: 'it-IT' }[I18N.lang] || 'en-US').format(n);
}

// The settings' Scanner card and the reminder in the main window. Until the counter of the roller
// set is known, the pages scanned since the scanner was new count for it.
function renderDevice() {
  const d = ui.conn.device || null;
  const unknown = T('settings.device.unknown');
  $('devModel').textContent = (d && d.model) || unknown;
  // the header names the model once the scanner told it, plain "Scanner" until then
  $('topModel').textContent = d && d.model ? d.model.replace(/^ScanSnap\s+/, '') : T('top.scanner');
  $('devFirmware').textContent = (d && d.firmware) || unknown;
  $('devUntested').hidden = !(d && d.untested);
  $('devOldName').hidden = !(d && d.old_name);
  $('devPinned').hidden = !(d && d.pinned);
  const on = ui.conn.state === 'connected' || ui.conn.state === 'profile_missing';
  $('devConn').textContent = on ? T('settings.device.wifi') : T('settings.device.wifi_off');
  if (!(d && d.glass_dirty)) ui.glassLater = false;
  $('glassBar').hidden = !(d && d.glass_dirty) || ui.glassLater;
  renderRescue();
  const total = d && typeof d.pages_total === 'number' ? d.pages_total : null;
  $('devPages').textContent = total === null ? unknown : fmtCount(total);
  $('devRoller').hidden = total === null;
  const due = total !== null && !!d.roller_due && !ui.rollerLater;
  $('rollerBar').hidden = !due;
  if (total === null) return;
  const max = d.roller_sheets;
  const args = { n: fmtCount(total), max: fmtCount(max) };
  $('devRollerText').textContent = T('settings.device.roller', args);
  $('devRollerBar').style.width = `${Math.min(100, (total / max) * 100)}%`;
  $('devRollerMeter').setAttribute('aria-valuemax', String(max));
  $('devRollerMeter').setAttribute('aria-valuenow', String(Math.min(total, max)));
  if (due) $('rollerText').textContent = total >= max ? T('roller.due', args) : T('roller.soon', args);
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

// ---------- the "Scan" shortcut ----------

// The shortcut as the settings store it (`Ctrl+Alt+S`) from a key press in its field; null for a
// modifier alone or a key a shortcut cannot take (the app checks the rest, see
// crates/lectoscan-app/src/hotkey.rs).
function shortcutFrom(e) {
  const c = e.code || '';
  let key = null;
  if (/^Key[A-Z]$/.test(c)) key = c.slice(3);
  else if (/^Digit[0-9]$/.test(c)) key = c.slice(5);
  else if (/^(F([1-9]|1[0-9]|2[0-4])|Numpad[0-9]|Space|Insert|Delete|Home|End|PageUp|PageDown|Arrow(Up|Down|Left|Right)|Pause)$/.test(c)) key = c;
  if (!key) return null;
  const mods = [];
  if (e.ctrlKey) mods.push('Ctrl');
  if (e.altKey) mods.push('Alt');
  if (e.shiftKey) mods.push('Shift');
  if (e.metaKey) mods.push('Win');
  return [...mods, key].join('+');
}

// The stored shortcut (`Ctrl+Alt+S`, Win is the Command key on a Mac) as the system writes it:
// the key names of the window's language (Strg, Umschalt), on a Mac its symbols without plus
// signs (⌃⌥S).
function hotkeyText(keys) {
  const names = {
    Ctrl: T('settings.hotkey.ctrl'),
    Alt: T('settings.hotkey.alt'),
    Shift: T('settings.hotkey.shift'),
    Win: T('settings.hotkey.win'),
  };
  return (keys || '').split('+').map((k) => names[k] || k).join(I18N.platform === 'mac' ? '' : '+');
}

function renderHotkeyState(v) {
  const keys = hotkeyText(v && v.keys);
  let text = '';
  if (v && v.state === 'active') text = T('settings.hotkey.active', { keys });
  else if (v && v.state === 'taken') text = T('settings.hotkey.taken', { keys });
  else if (v && v.state === 'failed') text = T('settings.hotkey.failed', { error: v.error || '' });
  $('hotkeyState').textContent = text;
  $('hotkeyState').classList.toggle('err', !!v && (v.state === 'taken' || v.state === 'failed'));
}

async function renderHotkey() {
  const s = ui.settings;
  $('hotkeyOn').checked = !!s.scan_hotkey;
  $('hotkeyKeys').value = hotkeyText(s.scan_hotkey_keys || 'Ctrl+Alt+S');
  try {
    renderHotkeyState(await invoke('hotkey_status'));
  } catch (e) {
    renderHotkeyState(null);
  }
}

function initHotkey() {
  const field = $('hotkeyKeys');
  $('hotkeyOn').onchange = () => saveSettings({ scan_hotkey: $('hotkeyOn').checked });
  // while the field has the focus the shortcut is let go, so pressing it records it here
  field.addEventListener('focus', () => { invoke('hotkey_pause', { pause: true }).then(renderHotkeyState, () => {}); });
  field.addEventListener('blur', () => { invoke('hotkey_pause', { pause: false }).then(renderHotkeyState, () => {}); });
  field.addEventListener('keydown', (e) => {
    // Tab still moves on
    if (e.key === 'Tab' && !e.ctrlKey && !e.altKey && !e.metaKey) return;
    e.preventDefault();
    e.stopPropagation();
    const keys = shortcutFrom(e);
    if (!keys) return; // a modifier alone: the key follows
    field.value = hotkeyText(keys);
    saveSettings({ scan_hotkey_keys: keys });
  });
}

// The accent colour in use: the theme's own, one of those offered or another.
function renderAccent(picking) {
  const accent = picking || (ui.settings && ui.settings.accent) || '';
  const mark = (b, on) => { b.classList.toggle('on', on); b.setAttribute('aria-pressed', on); };
  const offered = [...$('accents').children];
  mark($('accentNone'), !accent);
  for (const b of offered) mark(b, !picking && b.dataset.colour === accent);
  const own = !!picking || !!accent && !offered.some((b) => b.dataset.colour === accent);
  $('accentOwn').classList.toggle('on', own);
  const start = accent || (offered[0] && offered[0].dataset.colour);
  if (start && document.activeElement !== $('accentOwn')) $('accentOwn').value = start;
}

function renderSettings() {
  const s = ui.settings;
  if (!s) return;
  $('updateCheck').checked = s.update_check;
  $('autostart').checked = s.autostart;
  renderHotkey();
  $('notifySaved').checked = s.notify_saved !== false;
  $('panelProfiles').checked = s.panel_profiles !== false;
  const device = ui.conn && ui.conn.device;
  const chooses = s.panel_profiles !== false && !(device && device.panel_choice === false);
  $('profilesHint').textContent = chooses ? T('profiles.hint') : T('profiles.hint_off');
  renderProfileList();
  renderFavorites();
  renderOcr();
  if (document.activeElement !== $('language')) $('language').value = s.language || 'auto';
  if (document.activeElement !== $('appearance')) $('appearance').value = s.appearance || 'black';
  renderAccent();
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
  // continue scanning: finished by itself after so many seconds without a new scan (0: never);
  // paper in the feeder: rests so many seconds before the scan starts
  const minutes = (n) => (n === 1 ? T('settings.minute') : T('settings.minutes', { n }));
  const seconds = (n) => (n === 1 ? T('settings.second') : T('settings.seconds', { n }));
  fillChoice($('continueTimeout'), s.continue_timeout_secs ?? 300,
    [60, 120, 300, 600, 1800, 0].map((v) => [v, v ? minutes(v / 60) : T('settings.continue.never')]),
    (v) => saveSettings({ continue_timeout_secs: v }));
  fillChoice($('paperSettle'), s.paper_settle_secs ?? 2,
    [1, 2, 3, 5].map((v) => [v, seconds(v)]),
    (v) => saveSettings({ paper_settle_secs: v }));
  renderRaw(s);
}

// ---------- shared folders the scanner saves to by itself (iX1600, iX2500) ----------

async function refreshScanFolders() {
  try {
    renderScanFolders(await invoke('scanner_folders'));
  } catch (e) {
    renderScanFolders(null);
  }
}

function renderScanFolders(v) {
  const list = (v && v.folders) || [];
  // only for a scanner that can do it (showTab hides the cards of the other tabs)
  const off = !v || (!v.supported && !list.length);
  $('sfCard').dataset.off = off ? 'yes' : '';
  ui.sfAll = !v || v.all_options !== false;
  $('sfCard').hidden = off || ui.tab !== 'scanner';
  const box = $('sfList');
  box.hidden = !list.length;
  box.replaceChildren();
  for (const f of list) {
    const row = document.createElement('div');
    row.className = 'prow';
    row.setAttribute('role', 'listitem');
    row.innerHTML = '<span class="pname"><strong></strong><small></small></span>';
    row.querySelector('strong').textContent = f.name;
    const state = !f.has_password ? T('scanfolder.password_missing')
      : f.on_panel ? T('scanfolder.on_panel') : T('scanfolder.waiting');
    row.querySelector('small').textContent = f.address + (v.error && f.has_password ? '' : '  \u2014  ' + state);
    row.querySelector('small').title = f.address;
    const button = (text, onclick) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'pill ghost';
      b.textContent = text;
      b.setAttribute('aria-label', text + ': ' + f.name);
      b.onclick = onclick;
      row.append(b);
    };
    button(T('profiles.edit'), () => openScanFolder(f));
    button(T('profiles.delete'), async () => {
      try {
        renderScanFolders(await invoke('scanner_folder_delete', { id: f.id }));
        ui.settings = await invoke('settings_get');
        $('sfAdd').focus();
      } catch (e) {
        note(errText(e), true);
      }
    });
    box.append(row);
  }
  $('sfError').textContent = (v && v.error) || '';
  $('sfError').hidden = !(v && v.error);
}

function openScanFolder(f) {
  ui.scanFolder = f || null;
  const v = f || { name: 'NAS', address: '', user: '', dpi: 300, color: true, duplex: true, drop_blank: true, turn: false };
  $('sfEditTitle').textContent = f ? T('scanfolder.edit') : T('scanfolder.new');
  $('sfName').value = v.name;
  $('sfAddress').value = v.address;
  $('sfUser').value = v.user;
  $('sfPass').value = '';
  $('sfPass').placeholder = f && f.has_password ? T('settings.auto.unchanged') : '';
  // the iX2500 saves there at 300 dpi at most and does not turn pages
  const dpis = ui.sfAll ? [150, 200, 300, 600] : [150, 200, 300];
  $('sfTurn').parentElement.hidden = !ui.sfAll;
  $('sfDpi').replaceChildren(...dpis.map((d) => new Option(T('profiles.dpi', { dpi: d }), d, false, d === Math.min(v.dpi, dpis.at(-1)))));
  $('sfColor').checked = v.color;
  $('sfDuplex').checked = v.duplex;
  $('sfBlank').checked = v.drop_blank;
  $('sfTurn').checked = v.turn;
  $('sfEditError').hidden = true;
  $('sfEdit').hidden = false;
  $('sfName').focus();
}

function closeScanFolder() {
  $('sfEdit').hidden = true;
  $('sfPass').value = '';
  $('sfAdd').focus();
}

async function saveScanFolder() {
  const folder = {
    id: ui.scanFolder ? ui.scanFolder.id : '',
    name: $('sfName').value,
    address: $('sfAddress').value,
    user: $('sfUser').value,
    dpi: Number($('sfDpi').value),
    color: $('sfColor').checked,
    duplex: $('sfDuplex').checked,
    drop_blank: $('sfBlank').checked,
    turn: $('sfTurn').checked,
  };
  $('sfSave').disabled = true;
  $('sfEditError').hidden = true;
  try {
    const v = await invoke('scanner_folder_save', { folder, password: $('sfPass').value || null });
    ui.settings = await invoke('settings_get');
    renderScanFolders(v);
    closeScanFolder();
    // the panel gets it a moment later, or the scanner refuses it
    for (const ms of [4000, 12000, 30000, 60000]) setTimeout(() => { if (ui.view === 'settings') refreshScanFolders(); }, ms);
  } catch (e) {
    $('sfEditError').textContent = errText(e);
    $('sfEditError').hidden = false;
  } finally {
    $('sfSave').disabled = false;
  }
}

function wireScanFolders() {
  $('sfAdd').onclick = () => openScanFolder(null);
  $('sfSave').onclick = saveScanFolder;
  $('sfCancel').onclick = closeScanFolder;
  $('sfEdit').onkeydown = (e) => {
    if (e.key === 'Escape') { e.stopPropagation(); closeScanFolder(); }
    else if (e.key === 'Enter' && e.target.tagName === 'INPUT' && e.target.type !== 'checkbox') {
      // the key must not press the button that gets the focus afterwards
      e.preventDefault();
      saveScanFolder();
    }
  };
}

// ---------- original scans kept after saving ----------

function renderRaw(s) {
  $('glassCheck').checked = !!s.glass_check;
  $('glassCheck').onchange = () => saveSettings({ glass_check: $('glassCheck').checked });
  $('rawKeep').checked = !!s.raw_keep;
  $('rawKeep').onchange = () => saveSettings({ raw_keep: $('rawKeep').checked });
  fillChoice($('rawDays'), s.raw_days ?? 30, [7, 30, 90, 365].map((v) => [v, T('settings.raw.days_n', { n: v })]),
    (v) => saveSettings({ raw_days: v }));
  fillChoice($('rawLimit'), s.raw_limit_mb ?? 1000, [[500, '500 MB'], [1000, '1 GB'], [2000, '2 GB'], [5000, '5 GB']],
    (v) => saveSettings({ raw_limit_mb: v }));
  $('rawDays').disabled = $('rawLimit').disabled = !s.raw_keep;
  $('rawDelete').onclick = () => rawInfo('raw_scans_delete');
  if (ui.view === 'settings') {
    rawInfo('raw_scans_info');
    refreshScanFolders();
  }
}

// what is kept now and where; the button deletes all of it first
async function rawInfo(cmd) {
  try {
    const i = await invoke(cmd) || { documents: 0, bytes: 0, folder: '' };
    $('rawDelete').disabled = !i.documents;
    $('rawInfo').textContent = i.documents
      ? T('settings.raw.kept', { n: i.documents, mb: Math.max(1, Math.round(i.bytes / 1e6)), folder: i.folder })
      : T('settings.raw.none', { folder: i.folder });
  } catch (e) {
    note(errText(e), true);
  }
}

// Pages that were not saved when Lectoscan ended, offered while the window is free. Throwing them
// away takes a second click.
function renderRescue() {
  const r = ui.rescue;
  $('rescueBar').hidden = !(r && r.pages) || ui.pages.length > 0 || ui.busy || ui.saving || ui.conn.scanning;
  if ($('rescueBar').hidden) return;
  $('rescueText').textContent = T('rescue.text', { n: r.pages, when: savedAt(r.scanned) }) + (r.cut ? ' ' + T('rescue.cut') : '');
  $('rescueOpen').textContent = r.busy ? T('recent.again_busy') : T('rescue.open');
  $('rescueDrop').textContent = r.sure ? T('web.review_drop_sure') : T('quick.discard');
  $('rescueOpen').disabled = $('rescueDrop').disabled = !!r.busy;
}

async function rescue(cmd) {
  const r = ui.rescue;
  if (cmd === 'rescue_drop' && !r.sure) { r.sure = true; renderRescue(); return; }
  r.busy = true;
  renderRescue();
  try {
    // opened pages arrive as 'pages-added'
    await invoke(cmd);
    ui.rescue = await invoke('rescue_info');
  } catch (e) {
    r.busy = false;
    ui.banner = errText(e);
  }
  render();
}

// "Work on it again": the document's original scans as pages of the main window
async function workAgain(e) {
  const blocked = () => ui.pages.length || ui.busy || ui.saving || ui.conn.scanning;
  ui.recentError = null;
  try {
    if (blocked()) throw T('recent.again_pages');
    ui.recentBusy = true;
    ui.recentAgain = e.id;
    renderRecent();
    const pages = await invoke('recent_again', { id: e.id });
    if (blocked()) {
      await invoke('discard', { ids: pages.map((p) => p.id) });
      throw T('recent.again_pages');
    }
    // the same name: saving never overwrites, the new file gets a number
    $('name').value = e.files.length ? renameStart(e) : e.name;
    ui.nameTouched = true;
    ui.view = 'main';
    // blank pages that were saved stay in
    addPages({ pages: pages.map((p) => ({ ...p, keep: true })) });
  } catch (err) {
    ui.recentError = { id: e.id, text: errText(err) };
  } finally {
    ui.recentBusy = false;
    ui.recentAgain = null;
  }
  if (ui.view === 'recent') await loadRecent();
}

// A choice of numbers (`list`: value and text) with `value` chosen; a value set elsewhere (the
// settings file) is offered too. Left alone while it has the focus.
function fillChoice(sel, value, list, onChange) {
  if (document.activeElement === sel) return;
  const all = list.some(([v]) => v === value) ? list : list.concat([[value, String(value)]]);
  sel.replaceChildren();
  for (const [v, text] of all) {
    const o = document.createElement('option');
    o.value = String(v);
    o.textContent = text;
    sel.append(o);
  }
  sel.value = String(value);
  sel.onchange = () => onChange(Number(sel.value));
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

// The further folders to tick when a profile asks where to save, each with remove.
function renderFavorites() {
  const box = $('favList');
  const list = ui.settings.favorite_folders || [];
  box.replaceChildren();
  if (!list.length) {
    const none = document.createElement('div');
    none.className = 'hint';
    none.textContent = T('settings.folders.none');
    box.append(none);
  }
  list.forEach((f, i) => {
    const row = document.createElement('div');
    row.className = 'prow';
    row.setAttribute('role', 'listitem');
    row.innerHTML = '<span class="pname"><strong></strong><small></small></span>';
    row.querySelector('strong').textContent = shortFolder(f);
    row.querySelector('small').textContent = f;
    row.querySelector('small').title = f;
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'pill ghost';
    b.textContent = T('profiles.target_remove');
    b.onclick = async () => {
      await saveSettings({ favorite_folders: list.filter((_, j) => j !== i) });
      $('favAdd').focus();
    };
    row.append(b);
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

/** Whether a profile fills punch holes: as chosen, else (as `Profile::removes_holes`) on for
 * documents, off for JPEG files and the photo icon. */
function removesHoles(p) {
  if (typeof p.remove_holes === 'boolean') return p.remove_holes;
  return p.format !== 'jpeg' && p.panel_icon !== PHOTO_PANEL_ICON;
}

/** Whether a profile scans photos (as `Profile::is_photo`): JPEG files, the photo icon or
 * chosen for photos under "Use for". */
function isPhotoProfile(p) {
  return !p.automatic && (p.format === 'jpeg' || p.panel_icon === PHOTO_PANEL_ICON || useOf(p) === 'photos');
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
  $('peHoles').checked = removesHoles(p);
  $('peSharpen').checked = !!p.sharpen_text;
  $('pePhoto').checked = !!p.enhance_photos;
  // on unless switched off (profiles of older versions have no such field)
  $('peDouble').checked = p.double_feed !== false;
  $('peRotate').checked = p.auto_rotate;
  $('peBlank').checked = p.drop_blank;
  $('peOcr').checked = p.ocr;
  $('peMeta').checked = p.pdf_metadata !== false;
  $('peMrc').checked = !!p.high_compression;
  const sizes = [['smallest', T('profiles.file_size_smallest')], ['small', T('profiles.file_size_small')],
    ['normal', T('profiles.file_size_normal')], ['high', T('profiles.file_size_high')],
    ['highest', T('profiles.file_size_highest')]];
  $('peSize').replaceChildren(...sizes.map(([v, text]) => {
    const o = document.createElement('option');
    o.value = v;
    o.textContent = text;
    return o;
  }));
  $('peSize').value = sizes.some(([v]) => v === p.file_size) ? p.file_size : 'normal';
  if (!['off', 'separator', 'content', 'sheet', 'pages'].includes(p.split)) p.split = 'off';
  $('peSplit').replaceChildren(...[['off', T('profiles.split_off')], ['separator', T('profiles.split_separator')], ['content', T('profiles.split_content')],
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
  $('peUse').onchange = () => { p.use_for = $('peUse').value; renderEditor(); };
  $('peReceipt').checked = !!p.receipt_csv;
  $('peCard').checked = !!p.card_vcard;
  $('peReceipt').onchange = renderEditor;
  $('peCard').onchange = renderEditor;
  $('peContinue').checked = !!p.continue_scanning;
  $('pePaper').checked = !!p.scan_on_paper;
  // the waiting time before a scan started in the app (0: none)
  p.scan_wait_secs = p.scan_wait_secs || 0;
  fillChoice($('peWait'), p.scan_wait_secs,
    [0, 3, 5, 10, 15, 20, 30].map((v) => [v, v ? T('settings.seconds', { n: v }) : T('profiles.wait_none')]),
    (v) => { p.scan_wait_secs = v; });
  $('peError').hidden = true;
  // the password is never sent to the window; it only learns whether one is stored
  $('pePw').value = '';
  $('pePw2').value = '';
  ui.editHasPw = false;
  // the same for Paperless's token
  if (!['folder', 'paperless', 'both'].includes(p.destination)) p.destination = 'folder';
  // the targets are edited on a copy of their own
  p.targets = targetsOf(p).map((t) => ({ ...t }));
  $('peAsk').checked = !!p.ask_targets;
  // after saving: one of the actions, the program for "Open with"
  if (!['nothing', 'open', 'show_folder', 'open_with', 'email', 'print'].includes(p.after_save)) p.after_save = 'nothing';
  p.open_with = p.open_with || '';
  $('peAfter').replaceChildren(...[['nothing', T('after.nothing')], ['open', T('after.open')],
    ['show_folder', T('recent.show_folder')], ['open_with', T('after.open_with')], ['email', T('after.email')],
    ['print', T('after.print')]].map(([v, text]) => {
    const o = document.createElement('option');
    o.value = v;
    o.textContent = text;
    return o;
  }));
  $('peEmailTo').value = p.email_to || '';
  $('peEmailTo').oninput = () => {
    if ($('peError').textContent === T('after.invalid_email')) $('peError').hidden = true;
  };
  $('peAfter').value = p.after_save;
  $('peAfter').onchange = () => {
    p.after_save = $('peAfter').value;
    if ($('peError').textContent === T('after.invalid_email')) $('peError').hidden = true;
    renderEditor();
    if (p.after_save === 'open_with' && !p.open_with) $('peProgramPick').focus();
  };
  $('peProgram').value = p.open_with;
  $('pePlUrl').value = p.paperless_url || '';
  $('pePlToken').value = '';
  $('pePlCorr').value = p.paperless_correspondent || '';
  $('pePlType').value = p.paperless_document_type || '';
  $('pePlTags').value = (p.paperless_tags || []).join(', ');
  $('peDavUrl').value = p.webdav_url || '';
  $('peDavUser').value = p.webdav_user || '';
  $('peDavFolder').value = p.webdav_folder || '';
  $('peDavPw').value = '';
  const s3 = p.s3 || {};
  $('peS3Url').value = s3.url || '';
  $('peS3Bucket').value = s3.bucket || '';
  $('peS3Folder').value = s3.folder || '';
  $('peS3Region').value = s3.region || '';
  $('peS3Key').value = s3.key_id || '';
  $('peS3Secret').value = '';
  $('peS3CheckText').textContent = '';
  $('peS3CheckText').classList.remove('err');
  ui.editHasS3 = false;
  $('peDavCheckText').textContent = '';
  $('peDavCheckText').classList.remove('err');
  ui.editHasDavPw = false;
  $('pePlCheckText').textContent = '';
  $('pePlCheckText').classList.remove('err');
  ui.editHasToken = false;
  if (p.id) {
    invoke('profile_has_password', { id: p.id }).then((has) => {
      if (ui.edit !== p) return;
      ui.editHasPw = !!has;
      renderEditor();
    }, () => {});
    invoke('profile_has_webdav_password', { id: p.id }).then((has) => {
      if (ui.edit !== p) return;
      ui.editHasDavPw = !!has;
      renderEditor();
    }).catch(() => {});
    invoke('profile_has_s3_secret', { id: p.id }).then((has) => {
      if (ui.edit !== p) return;
      ui.editHasS3 = !!has;
      renderEditor();
    }).catch(() => {});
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
  const jpeg = p.format === 'jpeg';
  renderEditorTargets(p, jpeg);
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
  // Paperless-ngx among the targets (PDF only): its address, token and names
  const sends = sendsToPaperless(p);
  $('peConsumeHint').hidden = sends;
  $('pePaperless').hidden = !sends;
  $('pePlToken').placeholder = ui.editHasToken ? T('profiles.password_unchanged') : '';
  $('pePlHttp').hidden = !/^\s*http:\/\//i.test($('pePlUrl').value);
  $('peWebdav').hidden = !sendsToWebdav(p);
  $('peDavPw').placeholder = ui.editHasDavPw ? T('profiles.password_unchanged') : '';
  $('peDavHttp').hidden = !/^\s*http:\/\//i.test($('peDavUrl').value);
  $('peS3').hidden = !sendsToS3(p);
  $('peS3Secret').placeholder = ui.editHasS3 ? T('profiles.password_unchanged') : '';
  $('peS3Http').hidden = !/^\s*http:\/\//i.test($('peS3Url').value);
  $('peIcon').value = ui.editIconOther ? 'other' : String(p.panel_icon);
  $('peIconNr').hidden = !ui.editIconOther;
  $('peIconHint').hidden = !ui.editIconOther;
  // a JPEG has no text layer: the switch keeps its value for when the profile saves PDF again
  $('peOcr').disabled = jpeg;
  $('peOcrRow').classList.toggle('off', jpeg);
  $('peOcrHint').hidden = !jpeg;
  $('peMeta').disabled = jpeg;
  $('peMetaRow').classList.toggle('off', jpeg);
  $('peMrc').disabled = jpeg;
  $('peMrcRow').classList.toggle('off', jpeg);
  // photo enhancement only applies to photo profiles: the switch keeps its value for when the
  // profile scans photos again
  const photo = isPhotoProfile(p);
  $('pePhoto').disabled = !photo;
  $('pePhotoRow').classList.toggle('off', !photo);
  // JPEG files are one per page anyway: no splitting
  $('peSplitBox').hidden = jpeg;
  $('peSplitPages').hidden = p.split !== 'pages';
  const splitHint = p.split === 'separator' ? T('profiles.split_separator_hint') : p.split === 'content' ? `${T('profiles.split_content_hint')} ${T('profiles.split_content_move')}` : p.split !== 'off' ? T('profiles.split_hint') : '';
  $('peSplitHint').textContent = splitHint;
  $('peSplitHint').hidden = !splitHint;
  $('peSplitPrint').hidden = p.split !== 'separator';
  $('peExtractHint').hidden = !($('peReceipt').checked || $('peCard').checked);
  const act = p.after_save;
  $('peEmailBox').hidden = act !== 'email';
  $('peProgramBox').hidden = act !== 'open_with';
  $('peProgram').value = p.open_with || '';
  $('peProgram').title = p.open_with || '';
  const afterHint = act === 'open_with' ? T('after.program_hint') : act === 'email' ? T('after.email_hint')
    : act === 'print' ? T('after.print_hint') : '';
  $('peAfterHint').textContent = afterHint;
  $('peAfterHint').hidden = !afterHint;
  // the automatic profile scans colour at 300 dpi on both sides; the documents' own profiles
  // decide everything else
  const auto = !!p.automatic;
  $('peAutoHint').hidden = !auto;
  const own = [$('peTargetsBox'), $('pePattern').closest('label'), $('peDpi').closest('.field'),
    $('peColor').closest('.field'), $('peSides').closest('.field'), $('peFormat').closest('.field'), $('peSizeBox'), $('peMrcRow'),
    $('peUseBox'), $('peAfterBox'), $('peCrop').closest('label'), $('peClean').closest('label'), $('peHoles').closest('label'),
    $('peSharpen').closest('label'), $('pePhotoRow'), $('peRotate').closest('label'),
    $('peOcrRow'), $('peReceipt').closest('.pechecks')];
  for (const el of own) el.hidden = auto;
  if (auto) {
    for (const id of ['peProtectBox', 'pePwBox', 'pePaperless', 'peWebdav', 'peS3', 'peOcrHint', 'peExtractHint']) $(id).hidden = true;
  }
}

// The profile's targets in the editor: folders (the first is the main one) and Paperless-ngx,
// each with up, down and remove. A focused button keeps the focus on its row after a move.
function renderEditorTargets(p, jpeg) {
  const box = $('peTargets');
  const el = document.activeElement;
  const focused = el && el.closest('#peTargets') ? el.id : '';
  box.replaceChildren();
  const list = p.targets;
  const main = list.findIndex((t) => t.kind === 'folder');
  list.forEach((t, i) => {
    const row = document.createElement('div');
    row.className = 'prow';
    row.setAttribute('role', 'listitem');
    const info = document.createElement('span');
    info.className = 'pname';
    const name = document.createElement('strong');
    name.textContent = targetName(t);
    if (i === main) {
      const tag = document.createElement('span');
      tag.className = 'tag';
      tag.textContent = T('profiles.target_main');
      name.append(tag);
    }
    info.append(name);
    if (t.kind === 'folder') {
      const small = document.createElement('small');
      small.textContent = t.path;
      small.title = t.path;
      info.append(small);
    }
    row.append(info);
    const button = (key, text, cls, label, onclick, disabled) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.id = `peT${i}${key}`;
      b.className = 'pill ghost' + (cls ? ' ' + cls : '');
      b.textContent = text;
      if (label) { b.setAttribute('aria-label', label); b.title = label; }
      b.disabled = !!disabled;
      b.onclick = onclick;
      row.append(b);
    };
    const move = (to) => {
      const [x] = list.splice(i, 1);
      list.splice(to, 0, x);
      renderEditor();
      // the moved row keeps the focus: on the same arrow, or the other one at the edge
      const b = $(`peT${to}${to < i ? 'u' : 'd'}`);
      const other = $(`peT${to}${to < i ? 'd' : 'u'}`);
      (b && !b.disabled ? b : other).focus();
    };
    button('u', '↑', 'arrow', T('profiles.up'), () => move(i - 1), i === 0);
    button('d', '↓', 'arrow', T('profiles.down'), () => move(i + 1), i === list.length - 1);
    button('r', T('profiles.target_remove'), '', '', () => {
      list.splice(i, 1);
      renderEditor();
      $('peAddFolder').focus();
    });
    box.append(row);
  });
  if (focused && $(focused)) $(focused).focus();
  $('peAddWebdav').hidden = list.some((t) => t.kind === 'webdav');
  $('peAddS3').hidden = list.some((t) => t.kind === 's3');
  // Paperless-ngx takes PDFs only
  $('peAddPaperless').hidden = jpeg || list.some((t) => t.kind === 'paperless');
}

// "Test connection" for WebDAV, with the password typed now or the stored one
async function checkWebdav() {
  const p = ui.edit;
  if (!p) return;
  const out = $('peDavCheckText');
  out.classList.remove('err');
  out.textContent = T('profiles.paperless_checking');
  $('peDavCheck').disabled = true;
  try {
    out.textContent = await invoke('webdav_check', {
      url: $('peDavUrl').value.trim(),
      user: $('peDavUser').value.trim(),
      folder: $('peDavFolder').value.trim(),
      password: $('peDavPw').value || null,
      id: p.id || '',
    });
  } catch (e) {
    out.textContent = errText(e);
    out.classList.add('err');
  } finally {
    $('peDavCheck').disabled = false;
  }
}

// the S3 storage as typed in the editor
function editedS3() {
  return {
    url: $('peS3Url').value.trim(),
    region: $('peS3Region').value.trim(),
    bucket: $('peS3Bucket').value.trim(),
    folder: $('peS3Folder').value.trim(),
    key_id: $('peS3Key').value.trim(),
  };
}

// "Test connection" for S3, with the secret key typed now or the stored one
async function checkS3() {
  const p = ui.edit;
  if (!p) return;
  const out = $('peS3CheckText');
  out.classList.remove('err');
  out.textContent = T('profiles.paperless_checking');
  $('peS3Check').disabled = true;
  try {
    out.textContent = await invoke('s3_check', { place: editedS3(), secret: $('peS3Secret').value.trim() || null, id: p.id || '' });
  } catch (e) {
    out.textContent = errText(e);
    out.classList.add('err');
  } finally {
    $('peS3Check').disabled = false;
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
  $('peDavPw').value = '';
  $('peS3Secret').value = '';
  $('profEdit').hidden = true;
}

// Keep the editor in step with after_save::recipients. Rust checks again before every launch.
function validRecipients(value) {
  if (new TextEncoder().encode(value).length > 2048 || /\p{Cc}/u.test(value)) return false;
  const trim = (s) => s.replace(/^ +| +$/g, '');
  const list = trim(value);
  if (!list) return true;
  return list.replace(/[,;]$/, '').split(/[,;]/).every((part) => {
    let [local, domain, extra] = trim(part).split('@');
    if (!domain || extra !== undefined || !/^[\p{Alphabetic}\p{Number}.-]+$/u.test(domain)) return false;
    if (/[^\x00-\x7f]/.test(domain)) {
      try {
        domain = new URL('https://' + domain + '.invalid').hostname.slice(0, -8);
      } catch { return false; }
    }
    return local.length + 1 + domain.length <= 254
      && local.length <= 64 && !local.startsWith('-')
      && local.split('.').every((atom) => /^[a-z0-9!$'*+=^_\x60{|}~-]+$/i.test(atom))
      && domain.includes('.') && domain.split('.').every((label) =>
        /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/i.test(label));
  });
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
  if (!p.automatic && !p.targets.length) {
    $('peError').textContent = T('profiles.targets_none');
    $('peError').hidden = false;
    $('peAddFolder').focus();
    return;
  }
  const emailTo = $('peEmailTo').value;
  if (!p.automatic && p.after_save === 'email' && !validRecipients(emailTo)) {
    $('peError').textContent = T('after.invalid_email');
    $('peError').hidden = false;
    $('peEmailTo').focus();
    return;
  }
  if (!p.automatic && p.after_save === 'open_with' && !p.open_with) {
    $('peError').textContent = T('after.program_none');
    $('peError').hidden = false;
    $('peProgramPick').focus();
    return;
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
  let webdavPassword = null;
  if (sendsToWebdav(p)) {
    webdavPassword = $('peDavPw').value || null;
    const [problem, field] = !$('peDavUrl').value.trim() ? [T('webdav.error.no_url'), 'peDavUrl']
      : !$('peDavUser').value.trim() ? [T('webdav.error.no_user'), 'peDavUser']
      : !webdavPassword && !ui.editHasDavPw ? [T('webdav.error.no_password'), 'peDavPw'] : ['', ''];
    if (problem) {
      $('peError').textContent = problem;
      $('peError').hidden = false;
      $(field).focus();
      return;
    }
  }
  let s3Secret = null;
  if (sendsToS3(p)) {
    s3Secret = $('peS3Secret').value.trim() || null;
    const s3 = editedS3();
    const [problem, field] = !s3.url ? [T('s3.error.no_url'), 'peS3Url']
      : !s3.bucket ? [T('s3.error.no_bucket'), 'peS3Bucket']
      : !s3.key_id ? [T('s3.error.no_key'), 'peS3Key']
      : !s3Secret && !ui.editHasS3 ? [T('s3.error.no_secret'), 'peS3Secret'] : ['', ''];
    if (problem) {
      $('peError').textContent = problem;
      $('peError').hidden = false;
      $(field).focus();
      return;
    }
  }
  // the targets with the mirror an older version reads (folder, destination)
  const profile = {
    ...withMirror(p.targets.length ? p : { ...p, targets: targetsOf(p) }),
    ask_targets: $('peAsk').checked,
    panel_icon: icon,
    name: $('peName').value.trim(),
    name_pattern: $('pePattern').value.trim() || DEFAULT_PATTERN,
    crop: $('peCrop').checked,
    clean_background: $('peClean').checked,
    remove_holes: $('peHoles').checked,
    sharpen_text: $('peSharpen').checked,
    enhance_photos: $('pePhoto').checked,
    double_feed: $('peDouble').checked,
    auto_rotate: $('peRotate').checked,
    drop_blank: $('peBlank').checked,
    ocr: $('peOcr').checked,
    pdf_metadata: $('peMeta').checked,
    file_size: $('peSize').value,
    high_compression: $('peMrc').checked,
    split: p.split,
    split_pages: splitPages,
    receipt_csv: $('peReceipt').checked,
    card_vcard: $('peCard').checked,
    continue_scanning: $('peContinue').checked,
    scan_on_paper: $('pePaper').checked,
    scan_wait_secs: p.scan_wait_secs,
    use_for: p.use_for,
    paperless_url: $('pePlUrl').value.trim(),
    paperless_correspondent: $('pePlCorr').value.trim(),
    paperless_document_type: $('pePlType').value.trim(),
    paperless_tags: tags,
    webdav_url: $('peDavUrl').value.trim(),
    webdav_user: $('peDavUser').value.trim(),
    webdav_folder: $('peDavFolder').value.trim(),
    s3: editedS3(),
    after_save: p.after_save,
    // Keep a correction or a cleared list even when the action was changed afterwards.
    email_to: validRecipients(emailTo) ? emailTo.trim() : p.email_to || '',
    open_with: p.open_with,
  };
  try {
    ui.settings = await invoke('profile_save', { profile, password, token, webdavPassword, s3Secret });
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

// ---------- scanners of other makers (in the network; Linux: SANE too) ----------

// `found`: what the last search gave; the chosen one is offered without a search too
function renderSane() {
  const v = ui.sane;
  const off = !v || !v.supported;
  $('saneCard').dataset.off = off ? 'yes' : '';
  $('saneCard').hidden = off || ui.tab !== 'scanner';
  $('setupSane').hidden = off || ui.setupStep !== 1;
  if (off) return;
  const list = [...(ui.saneFound || [])];
  if (v.chosen && !list.some((s) => s.name === v.chosen.name)) list.unshift(v.chosen);
  $('saneUse').replaceChildren(new Option(T('sane.scansnap'), ''),
    ...list.map((s) => new Option(s.label, s.name)));
  $('saneUse').value = v.chosen ? v.chosen.name : '';
  $('sanePaper').value = v.paper;
}

async function loadSane() {
  try { ui.sane = await invoke('sane_view'); } catch (e) { ui.sane = null; }
  renderSane();
}

async function saneSearch() {
  $('saneSearch').disabled = true;
  $('saneText').textContent = T('sane.searching');
  try {
    ui.saneFound = await invoke('sane_search');
    $('saneText').textContent = ui.saneFound.length
      ? T('sane.found', { n: ui.saneFound.length }) : T('sane.none');
  } catch (e) { $('saneText').textContent = errText(e); }
  $('saneSearch').disabled = false;
  renderSane();
}

async function saneChoose() {
  const name = $('saneUse').value;
  const all = [...(ui.saneFound || []), ...(ui.sane.chosen ? [ui.sane.chosen] : [])];
  const scanner = all.find((s) => s.name === name) || null;
  $('saneUse').disabled = true;
  $('saneText').textContent = T('settings.scanner.connecting');
  try {
    ui.conn = await invoke('sane_choose', { scanner });
    $('saneText').textContent = ui.conn.state === 'connected' ? T('status.connected') : ui.conn.text;
  } catch (e) { $('saneText').textContent = errText(e); }
  $('saneUse').disabled = false;
  await loadSane();
  render();
}

// where the search does not reach: the address typed
async function saneAt() {
  const address = $('saneAt').value.trim();
  if (!address) { $('saneAt').focus(); return; }
  $('saneAtUse').disabled = true;
  $('saneText').textContent = T('settings.scanner.connecting');
  let found = null;
  try { found = await invoke('sane_at', { address }); } catch (e) { $('saneText').textContent = errText(e); }
  $('saneAtUse').disabled = false;
  if (!found) return;
  ui.saneFound = [...(ui.saneFound || []).filter((s) => s.name !== found.name), found];
  renderSane();
  $('saneUse').value = found.name;
  $('saneAt').value = '';
  await saneChoose();
}

// from the setup: straight to the card, and the search starts
async function saneSetup() {
  await openSettings();
  showTab('scanner');
  $('saneSearch').focus();
  saneSearch();
}

// ---------- which ScanSnap, when there are several ----------

function renderScannerUse() {
  const v = ui.scannerUse || { chosen: '', usb: [] };
  const list = [['', T('settings.scanner.use_auto')], ['wifi', T('settings.scanner.use_wifi')]];
  const usb = [...v.usb];
  if (v.chosen.startsWith('usb:') && !usb.includes(v.chosen.slice(4))) usb.push(v.chosen.slice(4));
  for (const model of usb) list.push(['usb:' + model, T('settings.scanner.use_usb', { model })]);
  // more than one answered the last search: each on its own
  const found = ui.scannersFound || [];
  if (found.length > 1) for (const f of found) list.push(['wifi ' + f.ip, T('settings.scanner.use_found', { model: f.model || 'ScanSnap', ip: f.ip })]);
  $('scannerUse').replaceChildren(...list.map(([value, text]) => new Option(text, value)));
  const at = 'wifi ' + $('ip').value;
  const listed = v.chosen.startsWith('wifi:') && list.some(([value]) => value === at);
  if (v.chosen.startsWith('wifi:') && !listed) $('scannerUse').add(new Option(T('settings.scanner.use_found', { model: 'ScanSnap', ip: $('ip').value }), v.chosen));
  $('scannerUse').value = listed ? at : v.chosen;
}

async function loadScannerUse() {
  try { ui.scannerUse = await invoke('scanner_choice'); } catch (e) { ui.scannerUse = null; }
  renderScannerUse();
}

async function chooseScanner() {
  const [choice, ip] = $('scannerUse').value.split(/ (?=\d+\.)/);
  $('scannerUse').disabled = true;
  $('testText').textContent = T('settings.scanner.connecting');
  try {
    ui.conn = await invoke('choose_scanner', { choice, ip: ip || null });
    $('testText').textContent = ui.conn.state === 'connected' ? T('status.connected') : ui.conn.text;
    $('ip').value = await invoke('scanner_ip');
  } catch (e) { $('testText').textContent = errText(e); }
  $('scannerUse').disabled = false;
  await loadScannerUse();
  await loadSane();
  render();
}

async function openSettings() {
  ui.view = 'settings';
  $('ip').value = await invoke('scanner_ip');
  $('testText').textContent = '';
  ui.autoToken = '';
  renderSettings();
  render();
  await loadScannerUse();
  await loadSane();
  await loadOcr();
  await loadAuto();
  await loadPush();
  await loadAir();
  await loadOldInstall();
}

// ---------- the app under its old name, Onyxscan ----------

// Windows: a note with a button that starts the old app's uninstaller; Linux: its package name.
async function loadOldInstall() {
  let old = null;
  try { old = await invoke('old_install'); } catch (e) { old = null; }
  $('oldInstall').hidden = !old;
  if (!old) return;
  $('oldInstallText').textContent = old.package
    ? T('settings.old.package', { package: old.package })
    : T('settings.old.installed');
  $('oldUninstall').hidden = !old.uninstaller;
  $('oldUninstallText').textContent = '';
}

async function oldUninstall() {
  try {
    await invoke('old_uninstall');
    $('oldUninstallText').textContent = T('settings.old.started');
  } catch (e) { $('oldUninstallText').textContent = errText(e); }
}

// The scanner still shows this computer as Onyxscan: write the new name, only on this click.
// iX2500: forget the pinned key after a reset or a new scanner; pairing then pins the new one
async function forgetCertificate() {
  $('devForget').disabled = true;
  try {
    ui.conn = await invoke('forget_certificate');
    $('devForgetText').textContent = T('settings.device.forgotten');
  } catch (e) { $('devForgetText').textContent = errText(e); }
  $('devForget').disabled = false;
  render();
}

async function panelRename() {
  $('devRename').disabled = true;
  $('devRenameText').textContent = T('settings.device.renaming');
  try {
    ui.conn = await invoke('panel_rename');
    $('devRenameText').textContent = T('settings.device.renamed');
  } catch (e) { $('devRenameText').textContent = errText(e); }
  $('devRename').disabled = false;
  render();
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

// ---------- notifications on the phone ----------

// What each service asks for: a server, whom it goes to, and the name of its secret.
const PUSH = {
  ntfy: { server: 'https://ntfy.sh', to: () => T('push.topic'), token: () => T('push.token_ntfy') },
  pushover: { to: () => T('push.user_key'), token: () => T('push.app_token') },
  gotify: { server: 'https://push.example.org', token: () => T('push.token') },
  telegram: { to: () => T('push.chat'), token: () => T('push.bot_token') },
  discord: { token: () => T('push.webhook') },
};

async function loadPush() {
  try {
    fillPush(await invoke('push_get'));
  } catch (e) {
    fillPush(null);
  }
}

function fillPush(v) {
  ui.push = v;
  $('pushService').value = (v && v.service) || 'off';
  $('pushServer').value = (v && v.server) || '';
  $('pushTo').value = (v && v.to) || '';
  $('pushSaved').checked = !!(v && v.saved);
  $('pushToken').value = '';
  renderPush();
}

function renderPush() {
  const f = PUSH[$('pushService').value];
  $('pushFields').hidden = !f;
  $('pushTest').hidden = !f;
  $('pushError').hidden = true;
  $('pushNote').textContent = '';
  if (!f) return;
  $('pushServerRow').hidden = !f.server;
  $('pushServer').placeholder = f.server || '';
  $('pushToRow').hidden = !f.to;
  $('pushToLabel').textContent = f.to ? f.to() : '';
  $('pushTopicHint').hidden = $('pushService').value !== 'ntfy';
  $('pushTokenLabel').textContent = f.token();
  const v = ui.push;
  $('pushToken').placeholder = v && v.has_token && v.service === $('pushService').value ? T('settings.auto.unchanged') : '';
}

async function pushDo(cmd) {
  const push = { service: $('pushService').value, server: $('pushServer').value, to: $('pushTo').value, saved: $('pushSaved').checked };
  const buttons = [$('pushSave'), $('pushTest')];
  buttons.forEach((b) => { b.disabled = true; });
  $('pushError').hidden = true;
  $('pushNote').textContent = '';
  try {
    const v = await invoke(cmd, { push, token: $('pushToken').value || null });
    if (cmd === 'push_set') {
      fillPush(v);
      ui.settings = await invoke('settings_get');
      note(T('settings.saved'));
    } else {
      $('pushNote').textContent = T('push.sent');
    }
  } catch (e) {
    $('pushError').textContent = errText(e);
    $('pushError').hidden = false;
  } finally {
    buttons.forEach((b) => { b.disabled = false; });
  }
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

// ---------- scanning from other devices (AirScan) ----------

async function loadAir() {
  try {
    ui.air = await invoke('airscan_get');
  } catch (e) {
    ui.air = null;
  }
  fillAir();
  renderAir();
}

function fillAir() {
  const a = (ui.settings && ui.settings.airscan) || {};
  $('airOn').checked = !!a.on;
  $('airPort').value = a.port || '';
}

function renderAir() {
  const v = ui.air;
  let text = '';
  if (v && v.error) text = v.error;
  else if (v && v.running && v.announced) text = T('settings.airscan.running', { name: v.name, port: v.port });
  else if (v && v.running) text = T('settings.airscan.not_announced', { port: v.port });
  $('airState').textContent = text;
  $('airState').hidden = !text;
  $('airState').classList.toggle('err', !!(v && v.error));
}

// the switch or the port changed: starts, restarts or stops at once
async function saveAir() {
  // a number field with something else in it reads as empty: say so instead of taking no port
  const port = $('airPort').validity.badInput ? -1 : Number($('airPort').value || 0);
  $('airOn').disabled = $('airPort').disabled = true;
  try {
    ui.air = await invoke('airscan_set', { on: $('airOn').checked, port: Number.isInteger(port) ? port : -1 });
    ui.settings = await invoke('settings_get');
    if (!ui.air.error) note(T('settings.saved'));
  } catch (e) {
    note(errText(e), true);
  } finally {
    $('airOn').disabled = $('airPort').disabled = false;
  }
  fillAir();
  renderAir();
}

// asks for the installed and missing languages anew (they change with the choice)
async function loadOcr() {
  try {
    ui.ocr = await invoke('ocr_languages');
  } catch (e) {
    ui.ocr = null;
  }
  try {
    ui.textModels = await invoke('text_models_info');
  } catch (e) {
    ui.textModels = null;
  }
  renderOcr();
}

// loads or deletes the PaddleOCR models; the choice in the settings goes with it
async function changeModels(cmd) {
  if (ui.modelsProgress) return;
  ui.modelsProgress = { done: 0, total: 0 };
  renderEngine();
  let failed = null;
  try {
    await invoke(cmd);
  } catch (e) {
    failed = e;
  }
  ui.modelsProgress = null;
  ui.settings = await invoke('settings_get');
  await loadOcr();
  if (failed) note(errText(failed), true);
  else note(T('settings.saved'));
}

async function setEngine(engine) {
  await saveSettings({ ocr_engine: engine });
  await loadOcr();
}

// What reads the text: the system's text recognition or PaddleOCR, which is loaded once first.
function renderEngine() {
  const m = ui.textModels || { ready: false, active: false };
  const busy = ui.modelsProgress;
  const system = (ui.ocr && ui.ocr.system) || '';
  $('ocrSystemName').textContent = {
    windows: T('settings.ocr.engine_windows'),
    macos: T('settings.ocr.engine_macos'),
  }[system] || 'Tesseract';
  $('ocrPaddle').checked = m.active;
  $('ocrSystem').checked = !m.active;
  $('ocrPaddle').disabled = !m.ready || !!busy;
  $('ocrSystem').disabled = !!busy;
  $('ocrPaddle').onchange = () => setEngine('paddle');
  $('ocrSystem').onchange = () => setEngine('system');
  $('ocrLoad').hidden = m.ready;
  $('ocrRemove').hidden = !m.ready;
  $('ocrLoad').disabled = $('ocrRemove').disabled = !!busy;
  $('ocrLoad').onclick = () => changeModels('text_models_fetch');
  $('ocrRemove').onclick = () => changeModels('text_models_remove');
  $('ocrLoadText').textContent = busy && !m.ready
    ? T('settings.ocr.paddle_loading', { percent: busy.total ? Math.floor(busy.done * 100 / busy.total) : 0 })
    : m.active ? T('settings.ocr.paddle_languages')
      : m.ready ? '' : T('settings.ocr.paddle_source');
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
  renderEngine();
  const paddle = !!(ui.textModels && ui.textModels.active);
  const o = ui.ocr || { system: '', installed: [], missing: [] };
  const chosen = s.ocr_languages || [];
  const same = (a, b) => a.toLowerCase() === b.toLowerCase();
  const pick = chosen.length > 0;
  $('ocrAuto').checked = !pick;
  $('ocrPick').checked = pick;
  $('ocrPick').disabled = !pick && !o.installed.length;
  const auto = {
    windows: T('settings.ocr.auto_windows'),
    macos: T('settings.ocr.auto_macos'),
    tesseract: T('settings.ocr.auto_tesseract'),
  }[o.system];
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
  // a list with one language looks broken without this
  const only = { windows: T('settings.ocr.only_windows'), tesseract: T('settings.ocr.only_tesseract') }[o.system];
  $('ocrOnly').textContent = only || '';
  $('ocrOnly').hidden = !pick || !only;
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
    } else if (o.system === 'macos') {
      // Vision's languages come with macOS: nothing to install
      $('ocrLangText').textContent = T('settings.ocr_lang.missing_macos', { languages: names });
      $('ocrLangCmd').textContent = '';
    } else {
      $('ocrLangText').textContent = T('settings.ocr_lang.missing_tesseract', { languages: names });
      $('ocrLangCmd').textContent = aptInstall(missing.map((l) => l.tag));
    }
    $('ocrLangCmd').hidden = !$('ocrLangCmd').textContent;
  }
  // how to add more languages
  const add = {
    windows: [T('settings.ocr.add_windows'), ''],
    tesseract: [T('settings.ocr.add_tesseract'), 'sudo apt install tesseract-ocr-fra'],
    missing: [paddle ? T('settings.ocr.no_tesseract_paddle') : T('settings.ocr.no_tesseract'), 'sudo apt install tesseract-ocr tesseract-ocr-deu tesseract-ocr-eng'],
  }[o.system];
  $('ocrAdd').hidden = !add;
  $('ocrOpenBox').hidden = o.system !== 'windows';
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
  $('setupSane').hidden = step !== 1 || !(ui.sane && ui.sane.supported);
  $('setupDone').hidden = step !== 3;
  $('setupError').hidden = !error;
  $('setupError').textContent = error || '';
}

// the first step's text follows the scanner: a user of its own on a touch panel (iX1600, iX1500,
// iX2500), the computer ScanSnap Home set up (iX1300), or the Wi-Fi password (iX500, iX100)
const setupStart = () => ({ vens_new: T('setup.start_ix1300'), vens_old: T('setup.start_ix500') })[ui.setupKind]
  || T('setup.start');

// asks the app which kind of scanner it is (the model seen last, else a search) and puts the
// fitting text into the first step while it is still shown
async function refreshSetupKind() {
  try {
    ui.setupKind = await invoke('setup_kind');
  } catch (e) {
    return;
  }
  if (ui.view === 'setup' && ui.setupStep === 1) $('setupText').textContent = setupStart();
}
const setupSelect = () => T('setup.select');

async function setupPair() {
  $('setupPair').disabled = true;
  try {
    // an iX500, iX100 or iX110 refused its password before: keep what was typed (empty: the
    // factory password again)
    if (!$('setupPwBox').hidden) await invoke('scanner_password_set', { password: $('setupPw').value });
    setupStep(2, T('setup.pairing'));
    // the iX2500 asks on its touch panel whether this computer may connect
    if (await invoke('pair_needs_panel')) setupStep(2, T('setup.confirm_panel'));
    const r = await invoke('pair');
    $('setupPwBox').hidden = true;
    $('setupPw').value = '';
    if (r.profile_written) setupStep(3, T('setup.ready'));
    else setupStep(2, setupSelect());
  } catch (e) {
    setupStep(1, setupStart(), errText(e));
    // the scanner wants its Wi-Fi password: ask for it with the factory hint
    if (await invoke('scanner_password_wanted').catch(() => false)) {
      $('setupPwBox').hidden = false;
      $('setupPw').focus();
    }
  } finally {
    $('setupPair').disabled = false;
  }
}

// ---------- backup ----------

// file dialogs cannot be clicked headless: the test driver sets a path (only fake builds use it)
const testPath = () => window.__lectoTestPath || null;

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
  if (info.identity !== 'take' && !info.settings_differ && !info.can_replace_identity) {
    restoreError(info.identity === 'kept'
      ? T('restore.nothing_kept')
      : T('restore.nothing'));
    return;
  }
  ui.restore = pick;
  $('rsId').textContent = info.can_replace_identity ? T('restore.id_different') : idPlan(info.identity);
  $('rsIdentityRow').hidden = $('rsWarning').hidden = !info.can_replace_identity;
  $('rsIdentity').checked = false;
  const s = info.settings;
  $('rsSetLabel').hidden = $('rsSet').hidden = !s;
  $('rsSet').textContent = s ? (info.settings_differ ? settingsSummary(s) : T('restore.same')) : '';
  $('rsReplaceRow').hidden = !(s && info.settings_differ);
  $('rsReplace').checked = true;
  $('rsHint').hidden = !(s && info.settings_differ && info.folder_missing);
  $('rsHint').textContent = T('restore.folder_missing');
  $('rsError').hidden = true;
  $('restore').hidden = false;
  updateRestore();
  ($('rsOk').disabled ? $('rsIdentity') : $('rsOk')).focus();
}

function updateRestore() {
  $('rsOk').disabled = ui.restore.info.can_replace_identity && !$('rsIdentity').checked
    && ($('rsReplaceRow').hidden || !$('rsReplace').checked);
}

function closeRestore() {
  ui.restore = null;
  $('restore').hidden = true;
}

async function backupImport(path, replace, replaceIdentity = false) {
  let done;
  try {
    done = await invoke('backup_import', { path, replaceSettings: replace, replaceIdentity });
  } catch (e) {
    if (!$('restore').hidden) { $('rsError').textContent = errText(e); $('rsError').hidden = false; }
    else restoreError(errText(e));
    return;
  }
  closeRestore();
  ui.settings = await invoke('settings_get');
  const parts = [];
  if (done.identity === 'take') parts.push(T('restore.done_id_taken'));
  if (done.identity === 'replaced') parts.push(T('restore.done_id_replaced'));
  if (done.identity === 'kept') parts.push(T('restore.done_id_kept'));
  if (done.settings_replaced) parts.push(T('restore.done_settings'));
  const text = parts.join(', ') || T('restore.done_nothing');
  if (ui.view === 'setup') {
    if (done.identity === 'take' || done.identity === 'replaced') setupStep(2, T('restore.done_connecting', { text }));
    else setupStep(1, T('restore.done_sentence', { text }));
  } else {
    $('ip').value = await invoke('scanner_ip');
    renderSettings();
    await loadAuto();
    await loadPush();
    await loadAir();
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
    // selected now (still without a profile): pair once more so the Lectoscan profile is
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
  const before = ui.conn;
  ui.fixing = kind;
  ui.fixError = '';
  render();
  try {
    const result = await work();
    if (kind !== 'ssh' || ui.conn === before || ui.conn.ending) ui.conn = result;
  } catch (e) {
    if (kind !== 'ssh' || ui.conn === before) ui.fixError = errText(e);
  } finally {
    ui.fixing = '';
    render();
  }
}

function endScanSnapHome() {
  if (ui.conn.scanning || ui.conn.ending || ui.busy || waitingFor(ui.conn)) return;
  const program = ui.conn.rival && ui.conn.rival_program;
  return fix('ssh', () => {
    if (program && ui.banner.includes(ui.conn.rival)) ui.banner = '';
    return invoke('end_scansnap_home', { program: program || null });
  });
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

// ---- text for finished PDFs of any program ----

// what is said about the files: { text, path, bad }; the last one is read while `busy`
const pdfText = { rows: [], busy: false, stop: false };

function renderPdfText() {
  $('pdfText').textContent = T(pdfText.busy ? 'common.cancel' : 'pdf_text.button');
  $('pdfTextList').replaceChildren(...pdfText.rows.map((r) => {
    const row = document.createElement('div');
    row.className = 'rrow';
    const text = document.createElement('div');
    text.className = 'rinfo' + (r.bad ? ' err' : '');
    text.textContent = r.text;
    row.append(text);
    if (r.path) {
      const box = document.createElement('div');
      box.className = 'ractions';
      for (const [key, cmd] of [['common.open', 'open_file'], ['recent.show_folder', 'pdf_text_show']]) {
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'pill ghost';
        b.textContent = T(key);
        b.onclick = () => invoke(cmd, { path: r.path });
        box.append(b);
      }
      row.append(box);
    }
    return row;
  }));
}

async function makeSearchable() {
  if (pdfText.busy) {
    pdfText.stop = true;
    invoke('pdf_text_stop');
    return;
  }
  let files;
  try {
    files = await invoke('pdf_text_pick', { paths: window.__lectoTestPaths || null });
  } catch (e) {
    pdfText.rows = [{ text: errText(e), bad: true }];
    renderPdfText();
    return;
  }
  if (!files || !files.length) return;
  Object.assign(pdfText, { rows: [], busy: true, stop: false });
  for (const path of files) {
    pdfText.rows.push({ text: T('pdf_text.reading', { name: path.split(/[\\/]/).pop() }) });
    renderPdfText();
    let row;
    try {
      const done = await invoke('pdf_text_read', { path });
      row = { text: done.text, path: done.path };
    } catch (e) {
      row = { text: errText(e), bad: true };
    }
    pdfText.rows.splice(-1, 1, row);
    if (pdfText.stop) break;
  }
  pdfText.busy = false;
  renderPdfText();
}

async function openRecent() {
  ui.view = 'recent';
  ui.recentEdit = null;
  ui.recentError = null;
  ui.recentSure = null;
  render();
  await loadRecent();
}

// Documents a server or the NAS did not take yet: they are sent again by themselves. The list
// hangs above the recently saved ones, and the button in the sidebar counts them.
async function loadUnsent() {
  try {
    ui.unsent = await invoke('unsent_list') || [];
  } catch (e) {
    ui.unsent = [];
  }
  if (!ui.unsent.some((u) => u.id === ui.unsentSure)) ui.unsentSure = '';
  renderUnsent();
}

function renderUnsent() {
  const list = ui.unsent;
  const at = document.activeElement && document.activeElement.dataset.unsent;
  $('toRecent').textContent = T('recent.title') + (list.length ? ` (${list.length})` : '');
  $('unsentBox').hidden = !list.length;
  $('unsentList').replaceChildren(...list.map(unsentRow));
  $('recentEmpty').hidden = list.length > 0 || (ui.recent || []).length > 0;
  if (at) {
    const again = [...$('unsentList').querySelectorAll('button')].find((b) => b.dataset.unsent === at && !b.disabled);
    if (again) again.focus();
  }
}

async function unsentCall(cmd, id) {
  if (cmd === 'unsent_drop' && ui.unsentSure !== id) { ui.unsentSure = id; renderUnsent(); return; }
  ui.unsentError = null;
  ui.unsentSure = '';
  try {
    await invoke(cmd, { id });
  } catch (err) {
    ui.unsentError = { id, text: errText(err) };
  }
  await loadUnsent();
}

function unsentRow(u) {
  const row = document.createElement('div');
  row.className = 'rrow';
  const info = document.createElement('div');
  info.className = 'rinfo';
  const name = document.createElement('span');
  name.className = 'rname';
  name.textContent = name.title = u.name;
  if (u.files > 1) {
    const m = document.createElement('span');
    m.className = 'tag';
    m.textContent = T('recent.files', { n: u.files });
    name.append(m);
  }
  info.append(name);
  const line = (text, cls, title) => {
    const l = document.createElement('small');
    l.textContent = text;
    l.title = title || text;
    if (cls) l.className = cls;
    info.append(l);
  };
  line(T('unsent.to', { target: u.target }) + ' \u00b7 ' + savedAt(u.time) + ' \u00b7 ' + plural(u.pages), '', u.folder);
  line(u.reason, 'why');
  line(u.sending ? T('unsent.sending') : u.next === null ? T('unsent.user') : T('unsent.next', { when: savedAt(u.next) }));
  const actions = document.createElement('div');
  actions.className = 'ractions';
  const button = (text, cmd, disabled) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'pill ghost';
    b.textContent = text;
    b.dataset.unsent = cmd + u.id;
    b.disabled = !!disabled;
    b.onclick = () => unsentCall(cmd, u.id);
    actions.append(b);
  };
  button(T('unsent.now'), 'unsent_now', u.sending);
  button(T('common.open'), 'unsent_open');
  button(ui.unsentSure === u.id ? T('web.review_drop_sure') : T('quick.discard'), 'unsent_drop', u.sending);
  row.append(info, actions);
  if (ui.unsentError && ui.unsentError.id === u.id) {
    const err = document.createElement('div');
    err.className = 'err';
    err.setAttribute('role', 'alert');
    err.textContent = ui.unsentError.text;
    row.append(err);
  }
  return row;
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
  $('recentEmpty').hidden = list.length > 0 || ui.unsent.length > 0;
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
    const done = edit.kind === 'rename'
      ? await invoke('recent_rename', { id: edit.id, name: edit.value })
      : await invoke('recent_move', { id: edit.id, profile: edit.value });
    ui.recentEdit = null;
    // renamed or moved, but the receipts list or the contact could not follow
    if (done && done.note) ui.recentError = { id: edit.id, text: done.note };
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
  if (cmd === 'recent_remove' || cmd === 'recent_delete' || ui.recentError) await loadRecent();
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
  // copies in the profile's other folders: each folder once
  const copies = [];
  for (const f of e.copies || []) {
    const dir = f.replace(/[\\/][^\\/]*$/, '');
    if (!copies.some((c) => sameFolder(c, dir))) copies.push(dir);
  }
  if (copies.length) line(T('recent.copies', { folders: copies.join(', ') }));
  if (e.paperless_task) line(T('recent.sent', { task: e.paperless_task }));
  else if (e.destination !== 'folder') line(T('recent.not_sent'));
  if (e.webdav) line(T('recent.webdav', { file: e.webdav }));
  if (e.s3) line(T('recent.s3', { file: e.s3 }));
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
    const sure = ui.recentSure === e.id;
    const del = button(actions, sure ? T('recent.delete_sure') : T('recent.delete'), 'pill ghost', () => {
      ui.recentSure = sure ? null : e.id;
      if (sure) recentCall('recent_delete', e.id);
      else {
        renderRecent();
        document.querySelector('#recentList [data-sure]')?.focus();
      }
    });
    del.title = T('recent.trash_hint');
    if (sure) del.dataset.sure = '';
  }
  // kept as scanned: also when the file is gone or went to Paperless-ngx only
  const again = (box) => {
    if (!e.raw) return;
    const b = button(box, ui.recentAgain === e.id ? T('recent.again_busy') : T('recent.again'), 'pill ghost', () => workAgain(e));
    b.title = T('recent.again_hint', { profile: (activeProfile() || { name: '' }).name });
  };
  if (e.missing || !e.files.length) again(actions);
  row.append(actions);
  if (!e.missing && e.files.length && !edit) {
    // open with, e-mail, print (asks first): the files of the document, its profile's program
    const box = document.createElement('div');
    box.className = 'after';
    drawAfter(box, e.pages, (action) => invoke('recent_after', { id: e.id, action }), { folder: false, cls: 'pill ghost' });
    again(box.querySelector('.afterrow'));
    row.append(box);
  }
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
  $('scanBtn').onclick = () => { ui.backs = null; doScan(); };
  $('backsBtn').onclick = scanBacks;
  $('scanCancel').onclick = cancelScan;
  $('collectFinish').onclick = save;
  $('bannerAgain').onclick = () => { ui.banner = ''; doScan(); };
  $('bannerClose').onclick = () => { ui.banner = ''; render(); };
  $('updateNotesBtn').onclick = () => { ui.updateNotes = !ui.updateNotes; render(); };
  $('updateInstall').onclick = updateInstall;
  $('updateInstallSettings').onclick = updateInstall;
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
  $('rescueOpen').onclick = () => rescue('rescue_open');
  $('rescueDrop').onclick = () => rescue('rescue_drop');
  $('glassLater').onclick = () => { ui.glassLater = true; render(); };
  $('rollerLater').onclick = () => { ui.rollerLater = true; render(); };
  $('updateNow').onclick = updateCheckNow;
  $('updateCheck').onchange = () => saveSettings({ update_check: $('updateCheck').checked });
  $('autoApi').onchange = renderAuto;
  $('autoMqtt').onchange = renderAuto;
  $('pushService').onchange = renderPush;
  $('pushSave').onclick = () => pushDo('push_set');
  $('pushTest').onclick = () => pushDo('push_test');
  $('autoSave').onclick = saveAuto;
  wireScanFolders();
  $('autoToken').onclick = newToken;
  $('airOn').onchange = saveAir;
  $('airPort').onchange = saveAir;
  $('retry').onclick = async () => {
    ui.conn = { ...ui.conn, state: 'searching', text: T('status.searching') };
    render();
    ui.conn = await invoke('test_connection');
    render();
  };
  $('endSsh').onclick = $('endRival').onclick = endScanSnapHome;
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
  $('viewPage').onclick = () => openViewer(ui.sel);
  $('frame').ondblclick = () => openViewer(ui.sel);
  $('pdfText').onclick = makeSearchable;
  $('addPages').onclick = addFiles;
  $('addFirst').onclick = addFiles;
  $('joinSide').onclick = () => joinPages(true);
  $('joinStack').onclick = () => joinPages(false);
  $('splitPage').onclick = splitPage;
  $('checkMarked').onclick = toggleMarked;
  $('moveTo').onchange = () => {
    const v = $('moveTo').value;
    $('moveTo').value = '';
    if (v !== '') moveToDoc(Number(v));
  };
  wireViewer();
  $('undo').onclick = () => {
    if (ui.editing) return;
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
    // the large view has its own keys
    if (viewer.open) { viewerKey(e); return; }
    if (dialogKey(e)) return;
    if (ui.view !== 'main' || e.target.tagName === 'INPUT' || e.target.tagName === 'SELECT' || !ui.pages.length) return;
    if (e.key === 'ArrowLeft' && ui.sel > 0) { ui.sel--; render(); }
    else if (e.key === 'ArrowRight' && ui.sel < ui.pages.length - 1) { ui.sel++; render(); }
    else if (e.key === 'Delete') $('remove').onclick();
    else if (e.key === 'r' || e.key === 'R') $('rotate').onclick();
    else if (e.key === 'z' && (e.ctrlKey || e.metaKey)) $('undo').onclick();
  });

  // recently saved
  $('toRecent').onclick = openRecent;
  $('toMain').onclick = () => { ui.view = 'main'; ui.recentEdit = null; render(); };

  // settings
  $('toSettings').onclick = openSettings;
  for (const b of $('tabs').children) b.onclick = () => showTab(b.dataset.tab);
  $('tabs').onkeydown = (e) => {
    const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
    if (!step) return;
    const all = [...$('tabs').children];
    const next = all[(all.findIndex((b) => b.dataset.tab === ui.tab) + step + all.length) % all.length];
    showTab(next.dataset.tab);
    next.focus();
  };
  showTab('general');
  // the panel's room and everything that grows in it (fields read, targets, errors)
  const grown = new ResizeObserver(fileFade);
  for (const e of [$('file'), ...$('file').children]) grown.observe(e);
  $('autostart').onchange = () => saveSettings({ autostart: $('autostart').checked });
  initHotkey();
  $('notifySaved').onchange = () => saveSettings({ notify_saved: $('notifySaved').checked });
  $('panelProfiles').onchange = () => saveSettings({ panel_profiles: $('panelProfiles').checked });
  $('ocrMain').onchange = () => saveSettings({ ocr: $('ocrMain').checked });
  $('ocrAuto').onchange = () => setOcr([]);
  $('ocrPick').onchange = pickOcr;
  $('ocrOpen').onclick = () => invoke('open_language_settings');
  // back from the system's settings: a language added there shows up
  window.addEventListener('focus', () => {
    if (ui.view === 'settings' && ui.tab === 'documents' && !ui.modelsProgress) loadOcr();
  });
  $('language').onchange = () => {
    // the window reloads in the new language: come back to the settings
    sessionStorage.setItem('lectoscan.view', 'settings');
    saveSettings({ language: $('language').value });
  };
  invoke('appearances').then((list) => {
    $('appearance').replaceChildren(...(list || []).map((a) => new Option(a.name, a.id)));
    if (ui.settings) $('appearance').value = ui.settings.appearance;
  }, () => {});
  $('appearance').onchange = () => saveSettings({ appearance: $('appearance').value });
  invoke('accents').then((list) => {
    $('accents').replaceChildren(...(list || []).map((a) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'swatch';
      b.title = a.name;
      b.setAttribute('aria-label', a.name);
      b.dataset.colour = a.colour;
      b.style.background = a.colour;
      b.onclick = () => saveSettings({ accent: a.colour });
      return b;
    }));
    renderAccent();
  }, () => {});
  $('accentNone').onclick = () => saveSettings({ accent: '' });
  // the window follows while the colour is being picked, at most once per frame
  let frame = 0, start = null;
  const preview = (colour) => document.dispatchEvent(new CustomEvent('accent-preview', { detail: colour }));
  $('accentOwn').onclick = () => { start = $('accentOwn').value; };
  $('accentOwn').oninput = () => {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      const colour = $('accentOwn').value;
      preview(colour);
      renderAccent(colour);
    });
  };
  $('accentOwn').onchange = () => {
    cancelAnimationFrame(frame);
    start = null;
    saveSettings({ accent: $('accentOwn').value });
  };
  // the picker was left without a choice (Escape): it has put its first colour back
  window.addEventListener('focus', () => setTimeout(() => {
    if (start === null || $('accentOwn').value !== start) return;
    start = null;
    preview((ui.settings && ui.settings.accent) || '');
    renderAccent();
  }, 200));
  // the frame editor's canvas is painted with the colours of the appearance
  document.addEventListener('appearance', drawCrop);
  $('ip').onchange = async () => {
    try { await invoke('set_scanner_ip', { ip: $('ip').value }); note(T('settings.saved')); }
    catch (e) { note(errText(e), true); }
  };
  $('scannerUse').onchange = chooseScanner;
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
    const { found, found_models: models, other } = await invoke('search');
    const parts = [];
    ui.scannersFound = found.map((ip, i) => ({ ip, model: models && models[i] }));
    if (found.length) {
      // the one in use stays when it answered too
      if (!found.includes($('ip').value)) $('ip').value = found[0];
      const list = found.map((ip, i) => (models && models[i] ? `${models[i]} (${ip})` : ip)).join(', ');
      parts.push(T('settings.scanner.found', { list }));
    }
    else if (!other.length) parts.push(T('settings.scanner.none_found'));
    if (other.length) {
      const list = other.map((o) => `${o.model || T('settings.scanner.unknown_model', { tag: o.tag })} (${o.ip})`).join(', ');
      parts.push(T('settings.scanner.unsupported', { list }));
    }
    renderScannerUse();
    $('testText').textContent = parts.join(' · ');
  };
  $('backupSave').onclick = backupSave;
  $('devRename').onclick = panelRename;
  $('devForget').onclick = forgetCertificate;
  $('oldUninstall').onclick = oldUninstall;
  $('diagSave').onclick = diagSave;
  $('backupLoad').onclick = backupLoad;
  $('rsIdentity').onchange = $('rsReplace').onchange = updateRestore;
  $('rsOk').onclick = () => {
    if (!ui.restore) return;
    return backupImport(ui.restore.path, !$('rsReplaceRow').hidden && $('rsReplace').checked,
      !$('rsIdentityRow').hidden && $('rsIdentity').checked);
  };
  $('rsCancel').onclick = closeRestore;
  $('restore').onkeydown = (e) => { if (e.key === 'Escape') closeRestore(); };
  // profiles
  $('profileNew').onclick = () => {
    const a = activeProfile() || {};
    // a copy of the automatic profile is an ordinary one
    openEditor({ ...a, id: '', panel_icon: DEFAULT_PANEL_ICON, name: T('profiles.copy_name', { name: a.name || '' }).trim(),
      automatic: false, use_for: a.automatic ? 'none' : a.use_for, last_targets: [] });
  };
  $('peAddFolder').onclick = async () => {
    const f = await invoke('pick_folder');
    const p = ui.edit;
    if (!f || !p) return;
    const t = { kind: 'folder', path: f };
    if (!p.targets.some((x) => sameTarget(x, t))) p.targets.push(t);
    renderEditor();
  };
  $('peAddPaperless').onclick = () => {
    const p = ui.edit;
    if (!p || p.targets.some((t) => t.kind === 'paperless')) return;
    p.targets.push({ kind: 'paperless' });
    renderEditor();
    $('pePlUrl').focus();
  };
  $('peAddWebdav').onclick = () => {
    const p = ui.edit;
    if (!p || sendsToWebdav(p)) return;
    p.targets.push({ kind: 'webdav' });
    renderEditor();
    $('peDavUrl').focus();
  };
  $('peAddS3').onclick = () => {
    const p = ui.edit;
    if (!p || sendsToS3(p)) return;
    p.targets.push({ kind: 's3' });
    renderEditor();
    $('peS3Url').focus();
  };
  $('peAsk').onchange = () => { if (ui.edit) ui.edit.ask_targets = $('peAsk').checked; };
  // further folders to tick after the scan
  $('favAdd').onclick = async () => {
    const f = await invoke('pick_folder');
    const list = (ui.settings && ui.settings.favorite_folders) || [];
    if (!f || list.some((x) => sameFolder(x, f))) return;
    await saveSettings({ favorite_folders: [...list, f] });
  };
  // a folder chosen for this document only, among the targets to tick
  $('targetAdd').onclick = async () => {
    const f = await invoke('pick_folder');
    if (!f) return;
    if (!ui.extraTargets.some((x) => sameFolder(x, f))) ui.extraTargets.push(f);
    ui.picked.set(JSON.stringify({ kind: 'folder', path: f }), true);
    render();
  };
  $('pePattern').oninput = renderEditor;
  $('peSave').onclick = saveEditor;
  $('pePlUrl').oninput = () => { $('pePlHttp').hidden = !/^\s*http:\/\//i.test($('pePlUrl').value); };
  $('pePlCheck').onclick = checkPaperless;
  $('peDavUrl').oninput = () => { $('peDavHttp').hidden = !/^\s*http:\/\//i.test($('peDavUrl').value); };
  $('peDavCheck').onclick = checkWebdav;
  $('peS3Url').oninput = () => { $('peS3Http').hidden = !/^\s*http:\/\//i.test($('peS3Url').value); };
  $('peS3Check').onclick = checkS3;
  // "Open with": the program comes from a file dialog only, checked by the app
  $('peProgramPick').onclick = async () => {
    const p = ui.edit;
    if (!p) return;
    try {
      const path = await invoke('pick_program');
      if (!path || ui.edit !== p) return;
      p.open_with = path;
      $('peError').hidden = true;
      renderEditor();
    } catch (e) {
      $('peError').textContent = errText(e);
      $('peError').hidden = false;
    }
  };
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
  $('repair').onclick = () => { ui.setupAsked = true; ui.view = 'setup'; setupStep(1, setupStart()); render(); refreshSetupKind(); };

  // setup
  $('setupPair').onclick = setupPair;
  $('setupPw').onkeydown = (e) => { if (e.key === 'Enter') setupPair(); };
  $('setupImport').onclick = backupLoad;
  $('setupSane').onclick = saneSetup;
  $('saneSearch').onclick = saneSearch;
  $('saneUse').onchange = saneChoose;
  $('saneAtUse').onclick = saneAt;
  $('saneAt').onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); saneAt(); } };
  $('sanePaper').onchange = async () => {
    try { await invoke('sane_paper', { paper: $('sanePaper').value }); note(T('settings.saved')); }
    catch (e) { note(errText(e), true); }
    loadSane();
  };
  $('setupDone').onclick = () => { ui.view = 'main'; render(); };
}

async function start() {
  await loadTexts();
  wire();
  review = makeReview($('reviewBox'), {
    pages: keptOrder,
    languages: () => ui.ocrLangs,
    // a corrected field or a new reading: the name follows the pattern again
    onView: (view) => {
      if (view.name) { $('name').value = view.name; ui.nameTouched = false; }
      render();
    },
  });
  marks = makeMarks(() => render());
  invoke('ocr_languages').then((o) => { ui.ocrLangs = (o && o.installed) || []; render(); }, () => {});
  ui.settings = await invoke('settings_get');
  ui.conn = await invoke('status');
  // no identity yet, or a scanner (iX2500) that has not approved this computer yet
  // (a scanner on USB needs no setup)
  await loadSane();
  if (!(await invoke('is_set_up')) || ui.conn.state === 'not_paired') {
    ui.setupAsked = false;
    ui.view = 'setup';
    setupStep(1, setupStart());
    refreshSetupKind();
  } else if (sessionStorage.getItem('lectoscan.view') === 'settings') {
    // reloaded after switching the language there
    await openSettings();
  }
  sessionStorage.removeItem('lectoscan.view');
  await refreshName(true);
  // saved while this window was closed and opened again
  await listen('pages-saved', (e) => {
    const gone = new Set(e.payload);
    if (!ui.pages.some((p) => gone.has(p.id))) return;
    ui.pages = ui.pages.filter((p) => !gone.has(p.id));
    ui.dropped = ui.dropped.filter((id) => !gone.has(id));
    ui.undo = [];
    ui.sel = 0;
    render();
  });
  restoreDoc(await invoke('main_restore'));
  ui.update = await invoke('update_known');
  render();

  await listen('scanner-state', (e) => {
    const c = e.payload;
    if (c.state === 'connected' || c.rival_program !== ui.conn.rival_program
        || c.scansnap_home !== ui.conn.scansnap_home) ui.fixError = '';
    ui.conn = c;
    if (ui.conn.state === 'connected' && ui.view === 'setup' && ui.setupStep === 1 && !ui.setupAsked) {
      // plugged in over USB meanwhile: nothing to set up any more
      ui.view = 'main';
    }
    if (ui.conn.state === 'not_paired' && ui.view === 'main') {
      ui.view = 'setup';
      ui.setupAsked = false;
      setupStep(1, setupStart());
      refreshSetupKind();
    }
    render();
    setupOnState();
  });
  // A quit may finish while a reopened window is loading. Keep newer events over the reply.
  if (ui.conn.ending || ui.conn.rival || ui.conn.scansnap_home) {
    const before = ui.conn;
    const latest = await invoke('status');
    if (ui.conn === before) { ui.conn = latest; render(); }
  }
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
  await listen('text-models-progress', (e) => {
    if (!ui.modelsProgress) return;
    ui.modelsProgress = e.payload;
    renderEngine();
  });
  await listen('update-progress', (e) => { ui.updateProgress = e.payload; render(); });
  // a document saved, renamed, moved or taken off the list (from any window or the tray)
  await listen('history-changed', () => { loadUnsent(); if (ui.view === 'recent') loadRecent(); });
  await listen('show-recent', openRecent);
  // an action after saving that ran by itself failed (e.g. no mail program)
  await listen('after-failed', (e) => { ui.afterFailed = e.payload; if (!ui.saving) { showAfterFailed(); render(); } });
  // listening now: scans that came while the window was closed, a scan asked for from the tray
  const waiting = await invoke('main_ready');
  for (const r of waiting.pages) { if (ui.view !== 'main') ui.view = 'main'; addPages(r); }
  if (waiting.start_scan) { ui.view = 'main'; doScan(); }
  else if (waiting.show_recent) openRecent();
  ui.rescue = await invoke('rescue_info');
  await loadUnsent();
  render();
}

start();
