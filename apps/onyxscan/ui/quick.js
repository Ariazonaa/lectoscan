'use strict';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

let savedPath = '';
let savedFolder = '';
let ocrOn = true;
let saveText = '';

function plural(n) { return n === 1 ? T('pages.one') : T('pages.many', { n }); }

// A button scan runs: the window opens at once and shows how far it is (`s`: the scanner state).
function showWait(s) {
  const p = s.progress;
  $('waitText').textContent = s.saving && !s.scanning ? T('file.saving')
    : p && p.stage === 'preparing' ? T('scan.preparing', { done: p.done, total: p.total })
    : T('scan.running');
  $('head').textContent = 'Onyxscan';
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
  $('head').textContent = 'Onyxscan';
  $('doneTitle').textContent = saved.failed ? T('saved.not_sent_title') : saved.sent ? T('saved.paperless_title')
    : several ? T('saved.documents', { n: saved.documents }) : T('saved.title');
  $('doneText').textContent = several ? (saved.paths || []).join('\n') : savedPath;
  $('doneText').hidden = !savedPath;
  $('openPdf').textContent = savedFolder ? T('saved.open_folder') : T('common.open');
  $('donePaperless').textContent = saved.note || '';
  $('donePaperless').hidden = !saved.note;
  $('donePaperless').classList.toggle('err', !!saved.failed);
  $('doneNote').hidden = !note;
  $('doneNote').textContent = note || '';
  $('openPdf').hidden = !savedPath;
  $('close').focus();
}

async function load() {
  const q = await invoke('quick_get');
  if (!q) {
    // no pages yet: a button scan is still running (or its pages are being saved)
    const s = await invoke('status');
    if (s.scanning || s.saving) showWait(s);
    else invoke('quick_close');
    return;
  }
  $('wait').hidden = true;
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
  $('parts').hidden = parts.length < 2;
  $('parts').textContent = parts.length > 1 ? T('file.documents', { n: parts.length, sizes: parts.join(', ') }) : '';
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
  box.hidden = !pages.length;
  $('name').value = q.name;
  $('target').textContent = q.destination === 'paperless' ? T('quick.target_paperless')
    : q.destination === 'both' ? T('quick.target_both', { folder: q.folder })
    : T('quick.target', { folder: q.folder });
  $('error').hidden = !q.result.error;
  $('error').textContent = q.result.error || '';
  $('save').disabled = !pages.length;
  $('review').hidden = !pages.length;
  $('drop').textContent = pages.length ? T('quick.discard') : T('common.close');
  $('name').focus();
  $('name').select();
}

async function save() {
  const name = $('name').value.trim();
  if (!name || $('save').disabled) return;
  for (const b of ['save', 'review', 'drop']) $(b).disabled = true;
  // reading the text takes a moment per page: say so, but not for quick saves
  const slow = setTimeout(() => { $('save').textContent = ocrOn ? T('file.reading_text') : T('file.saving'); }, 300);
  try {
    const r = await invoke('quick_save', { name });
    showDone(r.saved, r.note);
  } catch (e) {
    // a split scan may have saved some documents: show what is left
    await load();
    $('error').textContent = String(e);
    $('error').hidden = false;
  } finally {
    clearTimeout(slow);
    $('save').textContent = saveText;
    for (const b of ['save', 'review', 'drop']) $(b).disabled = false;
  }
}

$('save').onclick = save;
$('name').onkeydown = (e) => { if (e.key === 'Enter') save(); if (e.key === 'Escape' && !$('review').disabled) invoke('quick_review'); };
$('review').onclick = () => invoke('quick_review');
$('drop').onclick = () => invoke('quick_discard');
$('close').onclick = () => invoke('quick_close');
$('allRecent').onclick = () => invoke('quick_recent');
$('openPdf').onclick = () => {
  if (savedFolder) invoke('open_folder', { path: savedFolder });
  else invoke('open_file', { path: savedPath });
  invoke('quick_close');
};
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !$('done').hidden) invoke('quick_close'); });

loadTexts().then(() => {
  listen('quick-update', load);
  // while waiting: the progress of the scan (the pages themselves come with quick-update)
  listen('scanner-state', (e) => {
    if (!$('wait').hidden && (e.payload.scanning || e.payload.saving)) showWait(e.payload);
  });
  load();
});
