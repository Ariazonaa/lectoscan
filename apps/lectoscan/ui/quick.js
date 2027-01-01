'use strict';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

let savedPath = '';
let savedFolder = '';
// the buttons after saving (see after.js), drawn once per save
let after = null;
let afterKey = '';
let afterFailed = ''; // came before the saved document was shown
let ocrOn = true;
let saveText = '';
// the scan's profile is the automatic one: each document is saved with its own profile
let automatic = false;
// the profile asks where to save: the targets offered (see the app's `target_choices`), the
// user's ticks by target, folders chosen for this scan only, and the targets ticked now
let ask = false;
let offer = [];
let offerKey = '';
let picked = new Map();
let extra = [];
let ticked = [];
// continue scanning: the document waits for more paper; `direct`: "Finish" saves at once with
// the profile's name (the Scan button saves right away); a name typed meanwhile is kept
let collecting = false;
let direct = false;
let nameTouched = false;
// the document's pages as saved ([id, turn]) and the name its corrected fields give (fields.js)
let order = [];
let fieldName = '';
let fieldPages = '';
let ocrLangs = [];
const review = makeReview($('fieldsBox'), {
  quick: true,
  noTitle: true,
  pages: () => order,
  languages: () => ocrLangs,
  onView: (view) => {
    if (view.name) { fieldName = view.name; $('name').value = view.name; }
  },
  onDraw: (shown) => { $('fieldsWrap').hidden = !shown; },
});
const marks = makeMarks(() => showMarks());
let markPages = [];
// the profile's waiting time before a scan by shortcut counts down over what the window showed
// (`behind`: the view and its headings), which comes back when it is cancelled
let counting = false;
let behind = null;
// the running scan "Cancel" is for, and the one it was clicked for
let running = null;
let cancelled = 0;

function plural(n) { return n === 1 ? T('pages.one') : T('pages.many', { n }); }

// The waiting time before a scan by shortcut (`s`: the scanner state).
const counts = (s) => !!(s.waiting && s.waiting.quick && !s.scanning);
function showCountdown(s) {
  const first = !counting;
  if (first) {
    const id = ['open', 'done'].find((v) => !$(v).hidden && $('head').textContent);
    behind = id ? { id, head: $('head').textContent, profile: $('profile').textContent } : null;
  }
  counting = true;
  showWait(s);
  if (first) $('waitNow').focus();
}

// The countdown ended without a scan: what was there before, or nothing.
function endCountdown() {
  counting = false;
  if (!behind) { load(); return; }
  $('wait').hidden = true;
  $(behind.id).hidden = false;
  $('head').textContent = behind.head;
  $('profile').textContent = behind.profile;
}

// A button scan runs: the window opens at once and shows how far it is (`s`: the scanner state).
function showWait(s) {
  const p = s.progress;
  const wait = counts(s);
  running = s.scanning ? s.cancel : null;
  const ending = !!running && (running.asked || running.id === cancelled);
  $('sweep').hidden = wait;
  $('waitRow').hidden = !wait;
  $('scanRow').hidden = !running;
  $('scanCancel').disabled = ending;
  const between = !!running && running.finish;
  $('scanCancel').textContent = between ? T('collect.finish') : T('common.cancel');
  $('waitText').textContent = wait ? T('scan.waiting', { n: s.waiting.left })
    : ending ? (between ? T('scan.finishing') : running.runs_out ? T('scan.runs_out') : T('scan.cancelling'))
    : between ? T('scan.between')
    : s.saving && !s.scanning ? T('file.saving')
    : p && p.stage === 'preparing' ? T('scan.preparing', { done: p.done, total: p.total })
    : T('scan.running');
  $('head').textContent = 'Lectoscan';
  $('profile').textContent = '';
  $('wait').hidden = false;
  $('open').hidden = true;
  $('done').hidden = true;
}

// `saved`: what saving did ({ path, sent, failed, note }); `note`: saved with the active
// profile because the scan's own was deleted
function showDone(saved, note) {
  savedPath = saved.path || '';
  const several = saved.documents > 1;
  // several documents: "Open" opens their folder
  savedFolder = several && savedPath ? savedPath.replace(/[\\/][^\\/]*$/, '') : '';
  $('wait').hidden = true;
  $('open').hidden = true;
  $('done').hidden = false;
  $('head').textContent = 'Lectoscan';
  const copies = saved.copies || [];
  $('doneTitle').textContent = saved.waiting ? T('saved.waiting_title') : saved.missed ? T('saved.partly_title') : saved.failed ? T('saved.not_sent_title')
    : saved.sent ? T('saved.paperless_title')
    : saved.uploaded ? T('saved.webdav_title')
    : several ? T('saved.documents', { n: saved.documents }) : T('saved.title');
  // then the copies in the profile's other folders
  $('doneText').textContent = (several ? (saved.paths || []).join('\n') : savedPath)
    + (copies.length ? '\n' + T('saved.also') + '\n' + copies.join('\n') : '');
  $('doneText').hidden = !savedPath;
  $('openPdf').textContent = savedFolder ? T('saved.open_folder') : T('common.open');
  $('donePaperless').textContent = saved.note || '';
  $('donePaperless').hidden = !saved.note;
  $('donePaperless').classList.toggle('err', !!saved.failed);
  $('doneNote').hidden = !note;
  $('doneNote').textContent = note || '';
  $('openPdf').hidden = !savedPath;
  $('close').focus();
  showAfter(saved);
}

// Hand the saved files on; asks about printing at once when the profile prints after saving.
function showAfter(saved) {
  const files = saved.files || [];
  const toPrint = saved.print ? saved.print_files || files : [];
  const key = JSON.stringify([files, toPrint, saved.profile, saved.file_profiles]);
  if (key === afterKey) return;
  afterKey = key;
  if (!files.length && !toPrint.length) {
    // sent to Paperless-ngx only: no file on this PC
    $('doneAfter').hidden = true;
    after = null;
    return;
  }
  after = drawAfter($('doneAfter'), saved.pages, (action) => invoke('after_run', { action, files, profile: saved.profile, fileProfiles: saved.file_profiles }),
    { askPrint: saved.print && {
      // earlier stacks nobody answered for are asked about too
      pages: saved.print_pages || saved.pages,
      run: () => invoke('after_run', { action: 'print', files: toPrint, profile: saved.profile }),
      answered: () => invoke('print_answered', { files: toPrint }).catch(() => {}),
    } });
  if (afterFailed) after.fail(afterFailed);
  afterFailed = '';
}

async function load() {
  const now = await invoke('status');
  if (now && counts(now)) { showCountdown(now); return; }
  counting = false;
  const q = await invoke('quick_get');
  if (!q) {
    // no pages yet: a button scan is still running (or its pages are being saved)
    const s = await invoke('status');
    if (s.scanning || s.saving) showWait(s);
    else invoke('quick_close');
    return;
  }
  collecting = !!q.collecting && !q.saved;
  direct = !!q.direct;
  if (!collecting) nameTouched = false;
  if (collecting) {
    // more pages are being scanned for this document: show how far, the pages come after
    const s = await invoke('status');
    if (s.scanning) { showWait(s); return; }
  }
  $('wait').hidden = true;
  automatic = !!q.automatic;
  // saving uses the scan's profile: its folder, format and processing (JPEG: no text
  // recognition), even when the main window chose another one meanwhile
  ocrOn = q.ocr && q.format !== 'jpeg';
  $('profile').textContent = q.profile;
  saveText = q.format === 'jpeg' ? T('file.save_jpeg') : T('quick.save');
  $('save').textContent = saveText;
  if (q.saved) { showDone(q.saved, q.note); return; }
  $('note').hidden = !q.note;
  $('note').textContent = q.note || '';
  const all = q.result.pages;
  // blank pages are left out of the PDF (as in the main window), unless every page is blank
  const blank = q.drop_blank ? all.filter((p) => p.blank).length : 0;
  const pages = blank && blank < all.length ? all.filter((p) => !p.blank) : all;
  const gone = all.length - pages.length;
  $('open').hidden = false;
  $('done').hidden = true;
  $('head').textContent = all.length ? T('quick.scanned', { pages: plural(all.length) }) : T('quick.nothing');
  $('blank').hidden = !gone;
  $('blank').textContent = T('file.blank_dropped', { pages: plural(pages.length), n: gone });
  // the profile splits the scan: how many documents, with their pages
  const parts = q.parts || [];
  // the automatic profile lists its documents below instead
  $('parts').hidden = parts.length < 2 || automatic;
  $('parts').textContent = parts.length > 1 ? T('file.documents', { n: parts.length, sizes: parts.join(', ') }) : '';
  order = pages.map((p) => [p.id, (p.rotate || 0) % 360]);
  // another scan: the name comes from its own fields
  const ids = JSON.stringify(order.map(([id]) => id));
  if (ids !== fieldPages) { fieldPages = ids; fieldName = ''; }
  review.refresh([q.profile, automatic, I18N.lang]);
  markPages = all.map((p) => ({ ...p, kept: pages.includes(p) }));
  marks.load(all.map((p) => p.id));
  showMarks();
  const box = $('sheets');
  box.replaceChildren();
  for (const p of pages.slice(0, 3)) {
    const img = document.createElement('img');
    img.src = (navigator.userAgent.includes('Windows') ? 'http://page.localhost/' : 'page://localhost/') + p.id;
    const r = (p.rotate || 0) % 360;
    if (r) img.style.transform = `rotate(${r}deg)` + (r % 180 ? ' scale(.7)' : '');
    img.alt = '';
    box.append(img);
  }
  if (pages.length > 3) {
    const more = document.createElement('span');
    more.className = 'more';
    more.textContent = `+${pages.length - 3}`;
    box.append(more);
  }
  // several documents of the automatic profile need the room for their list
  box.hidden = !pages.length || (automatic && (q.docs || []).length > 1);
  if (!(collecting && nameTouched)) $('name').value = fieldName || q.name;
  // saved at once on "Finish": named by the profile's pattern, into its own targets
  $('name').closest('label').hidden = automatic || (collecting && direct);
  $('collect').hidden = !collecting;
  $('collectAuto').hidden = !(collecting && q.timeout_secs > 0);
  $('collectAuto').textContent = T('collect.auto', { min: Math.max(1, Math.round((q.timeout_secs || 0) / 60)) });
  $('save').textContent = collecting ? T('collect.finish') : saveText;
  showDocs(q);
  $('target').textContent = automatic ? T('quick.target_auto') : T('quick.target', { targets: q.targets });
  // asked where to save: the targets to tick instead of the profile's own
  // (not when "Finish" saves at once: then the profile's own targets take it)
  ask = !!q.ask && !(collecting && direct);
  const key = JSON.stringify([q.profile, q.offer]);
  if (key !== offerKey) { offerKey = key; picked = new Map(); extra = []; }
  offer = q.offer || [];
  $('target').hidden = ask;
  $('targetBox').hidden = !ask;
  if (ask) drawTargets();
  $('error').hidden = !q.result.error;
  $('error').textContent = q.result.error || '';
  $('save').disabled = !pages.length;
  $('review').hidden = !pages.length;
  $('drop').textContent = pages.length ? T('quick.discard') : T('common.close');
  if (collecting) $('more').focus();
  else if (automatic) $('save').focus();
  else { $('name').focus(); $('name').select(); }
}

// "Finish" when the Scan button saves right away: the app saves the collected document now and
// the window shows the result (quick-update).
async function finish() {
  for (const b of ['save', 'review', 'drop', 'more']) $(b).disabled = true;
  try {
    await invoke('quick_finish');
  } finally {
    for (const b of ['save', 'review', 'drop', 'more']) $(b).disabled = false;
  }
}

// The automatic profile's documents: what each was recognised as, and the profile it is saved
// with (a choice; the window remembers it).
function showDocs(q) {
  const box = $('docs');
  box.replaceChildren();
  const docs = q.automatic ? q.docs || [] : [];
  docs.forEach((d, i) => {
    const row = document.createElement('label');
    row.className = 'autodoc';
    const text = document.createElement('span');
    text.textContent = T('auto.recognised', { n: i + 1, kind: d.kind_name, pages: plural(d.pages.length) });
    const sel = document.createElement('select');
    sel.className = 'input';
    for (const [id, name] of q.profiles || []) {
      const o = document.createElement('option');
      o.value = id;
      o.textContent = name;
      sel.append(o);
    }
    sel.value = d.profile;
    // where the chosen profile saves
    const to = document.createElement('span');
    to.className = 'to';
    to.textContent = T('quick.target', { targets: d.targets });
    sel.onchange = () => {
      const p = (q.profiles || []).find(([id]) => id === sel.value);
      if (p) to.textContent = T('quick.target', { targets: p[2] });
      invoke('quick_choose', { first: d.pages[0], profile: sel.value }).catch(() => {});
    };
    row.append(text, sel, to);
    box.append(row);
  });
  box.hidden = !docs.length;
}

// Draws the targets to tick; a tick changed by keyboard keeps its focus.
function drawTargets() {
  const el = document.activeElement;
  const focused = el && el.closest('#targetList') ? el.id : '';
  ticked = renderTargetList($('targetList'), offer, picked, extra, drawTargets);
  if (focused && $(focused)) $(focused).focus();
}

// How many pages have a hint, the reasons in the tooltip (page numbers as in the document).
function showMarks() {
  const lines = [];
  let n = 0;
  let count = 0;
  for (const p of markPages) {
    // pages left out are not looked at
    if (!p.kept) continue;
    n++;
    const hints = marks.of(p, true);
    if (!hints.length) continue;
    count++;
    lines.push(T('mark.page', { n }) + ': ' + hints.map((h) => h.text).join(', '));
  }
  $('marks').hidden = !count;
  $('marks').textContent = count === 1 ? T('mark.quick_one') : T('mark.quick_many', { n: count });
  $('marks').title = lines.join('\n');
}

async function save() {
  if (collecting && direct) {
    if (!$('save').disabled) await finish();
    return;
  }
  // a field typed into just now goes into the name and the files first
  await review.settle();
  const name = $('name').value.trim();
  // the automatic profile names each document by its own profile's pattern
  if ((!name && !automatic) || $('save').disabled) return;
  if (ask && !ticked.length) {
    $('error').textContent = T('targets.none');
    $('error').hidden = false;
    return;
  }
  for (const b of ['save', 'review', 'drop']) $(b).disabled = true;
  // reading the text takes a moment per page: say so, but not for quick saves
  const slow = setTimeout(() => { $('save').textContent = ocrOn ? T('file.reading_text') : T('file.saving'); }, 300);
  try {
    const r = await invoke('quick_save', { name, targets: ask ? ticked : null });
    // saving finishes a document collected with "Continue scanning"
    collecting = false;
    showDone(r.saved, r.note);
  } catch (e) {
    // a split scan may have saved some documents: show what is left
    await load();
    $('error').textContent = String(e);
    $('error').hidden = false;
  } finally {
    clearTimeout(slow);
    $('save').textContent = collecting ? T('collect.finish') : saveText;
    for (const b of ['save', 'review', 'drop']) $(b).disabled = false;
  }
}

// The window grows to show everything (the fields read, the hints): the app makes it as tall as
// the page asks for, up to the screen's height; beyond that the content scrolls and the buttons
// stay at the bottom. 0: the window's own height is enough (another view is shown).
let fitAsked = -1;
let fitFrame = 0;
function fit() {
  if (fitFrame) return;
  fitFrame = requestAnimationFrame(() => {
    fitFrame = 0;
    const need = $('open').hidden ? 0
      : Math.ceil(document.querySelector('.qhead').offsetHeight + $('openContent').offsetHeight + $('openEnd').offsetHeight);
    if (need === fitAsked) return;
    fitAsked = need;
    invoke('quick_fit', { height: need }).catch(() => {});
  });
}
const fitWatch = new ResizeObserver(fit);
for (const el of [document.querySelector('.qhead'), $('openContent'), $('openEnd')]) fitWatch.observe(el);

$('save').onclick = save;
$('more').onclick = () => invoke('quick_more').catch(() => {});
$('name').oninput = () => { nameTouched = true; };
$('name').onkeydown = (e) => { if (e.key === 'Enter') save(); if (e.key === 'Escape' && !$('review').disabled) invoke('quick_review'); };
$('review').onclick = () => invoke('quick_review');
$('drop').onclick = () => invoke('quick_discard');
$('close').onclick = () => invoke('quick_close');
$('waitNow').onclick = () => invoke('scan_wait', { start: true });
$('waitCancel').onclick = () => invoke('scan_wait', { start: false });
$('scanCancel').onclick = () => {
  if (!running) return;
  cancelled = running.id;
  $('scanCancel').disabled = true;
  $('waitText').textContent = running.finish ? T('scan.finishing') : running.runs_out ? T('scan.runs_out') : T('scan.cancelling');
  invoke('scan_cancel', { id: cancelled }).catch(() => { cancelled = 0; $('scanCancel').disabled = false; });
};
$('allRecent').onclick = () => invoke('quick_recent');
$('targetAdd').onclick = async () => {
  const f = await invoke('pick_folder');
  if (!f) return;
  if (!extra.some((x) => sameTarget({ kind: 'folder', path: x }, { kind: 'folder', path: f }))) extra.push(f);
  picked.set(JSON.stringify({ kind: 'folder', path: f }), true);
  drawTargets();
};
$('openPdf').onclick = () => {
  if (savedFolder) invoke('open_folder', { path: savedFolder });
  else invoke('open_file', { path: savedPath });
  invoke('quick_close');
};
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape') return;
  if (!$('waitRow').hidden && !$('wait').hidden) invoke('scan_wait', { start: false });
  else if (!$('done').hidden) invoke('quick_close');
});

loadTexts().then(() => {
  invoke('ocr_languages').then((o) => { ocrLangs = (o && o.installed) || []; review.draw(); }, () => {});
  listen('quick-update', load);
  // continue scanning: no new paper in time, the document is saved as the Save button does
  listen('quick-finish', () => { if (!$('open').hidden) save(); });
  // while waiting: the progress of the scan (the pages themselves come with quick-update); a
  // document waiting for more paper shows it too once the next scan starts
  // an action after saving that ran by itself failed (e.g. no mail program)
  listen('after-failed', (e) => {
    if (after && !$('done').hidden) after.fail(e.payload);
    else afterFailed = e.payload;
  });
  listen('scanner-state', (e) => {
    if (counts(e.payload)) { showCountdown(e.payload); return; }
    if (counting && !e.payload.scanning) { endCountdown(); return; }
    counting = false;
    const waiting = !$('wait').hidden || (collecting && !$('open').hidden);
    if (waiting && (e.payload.scanning || e.payload.saving)) showWait(e.payload);
  });
  // the window opens hidden: it comes up with its first view drawn, not as an empty black box
  load().finally(() => invoke('quick_ready').catch(() => {}));
});
