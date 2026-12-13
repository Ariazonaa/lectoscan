'use strict';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

let savedPath = '';
let ocrOn = true;
let saveText = '';

function plural(n) { return n === 1 ? T('pages.one') : T('pages.many', { n }); }

function showDone(path) {
  savedPath = path;
  $('open').hidden = true;
  $('done').hidden = false;
  $('head').textContent = 'Onyxscan';
  $('doneText').textContent = path;
  $('close').focus();
}

async function load() {
  const q = await invoke('quick_get');
  if (!q) { invoke('quick_close'); return; }
  const s = await invoke('settings_get');
  // saving uses the profile's folder and format (JPEG: no text recognition)
  ocrOn = s.ocr && q.format !== 'jpeg';
  $('profile').textContent = q.profile;
  saveText = q.format === 'jpeg' ? T('file.save_jpeg') : T('quick.save');
  $('save').textContent = saveText;
  if (q.saved) { showDone(q.saved); return; }
  const all = q.result.pages;
  // blank pages are left out of the PDF (as in the main window), unless every page is blank
  const blank = s.drop_blank ? all.filter((p) => p.blank).length : 0;
  const pages = blank && blank < all.length ? all.filter((p) => !p.blank) : all;
  const gone = all.length - pages.length;
  $('open').hidden = false;
  $('done').hidden = true;
  $('head').textContent = all.length ? T('quick.scanned', { pages: plural(all.length) }) : T('quick.nothing');
  $('blank').hidden = !gone;
  $('blank').textContent = T('file.blank_dropped', { pages: plural(pages.length), n: gone });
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
  $('target').textContent = T('quick.target', { folder: q.folder });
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
    showDone(await invoke('quick_save', { name }));
  } catch (e) {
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
$('openPdf').onclick = () => { invoke('open_file', { path: savedPath }); invoke('quick_close'); };
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !$('done').hidden) invoke('quick_close'); });

loadTexts().then(() => {
  listen('quick-update', load);
  load();
});
