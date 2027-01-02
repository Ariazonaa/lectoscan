// The web interface of the service. Everything shown comes from /api (see src/web/mod.rs); texts
// come from the language files, and text from outside only ever goes into textContent.
'use strict';

const $ = (id) => document.getElementById(id);
const VIEWS = ['scan', 'profiles', 'settings', 'setup', 'login', 'pair'];
let strings = {};
let lang = 'en';
let view = '';
let st = null; // the last answer of /api/state
let all = { profiles: [], scans: '', on_panel: true };
let picked = ''; // the profile to scan with
let docs = [];
let doc = null; // the document shown
const chosen = new Set(); // the ids of the documents chosen in the list
let sureToDelete = false; // Delete was clicked once
let page = 1;
let edit = null; // the profile in the form
let seen = null; // scans ended, as last seen
let lastDoc = null;
let timer = 0;
let pairStep = '';
let draft = null; // the scan waiting to be looked at
let draftSeen = null; // its version as last loaded
let large = 0; // the page shown large
let sureToDrop = ''; // the waiting document whose Discard was clicked once
let shownWaiting = ''; // the waiting documents as last shown

function T(key, args) {
  let s = strings[key] || key;
  for (const [k, v] of Object.entries(args || {})) s = s.replaceAll('{' + k + '}', v);
  return s;
}

async function api(method, path, body) {
  let r;
  try {
    r = await fetch('/api/' + path, {
      method, headers: body ? { 'Content-Type': 'application/json' } : {}, body: body && JSON.stringify(body),
    });
  } catch {
    throw new Error(T('web.offline'));
  }
  const data = await r.json().catch(() => ({}));
  if (r.status === 401 && view !== 'login' && view !== 'setup') await begin();
  if (!r.ok) throw new Error(data.error || String(r.status));
  return data;
}

function note(id, text, bad) {
  $(id).textContent = text || '';
  $(id).classList.toggle('bad', !!bad);
}

// runs `f` for a click or a form; its button waits, an error is shown in the note `id`
function act(el, id, f) {
  const form = el.tagName === 'FORM';
  el.addEventListener(form ? 'submit' : el.tagName === 'SELECT' ? 'change' : 'click', async (ev) => {
    ev.preventDefault();
    const b = form ? el.querySelector('button.main, button:not([type=button])') : el;
    if (b.disabled) return;
    b.disabled = true;
    note(id, '');
    try {
      await f();
    } catch (e) {
      note(id, e.message, true);
    } finally {
      b.disabled = false;
      if (st) showState();
    }
  });
}

// shows a text; the browser's own translation leaves the program's name alone (it is also the name
// to look for on the scanner)
function say(e, text) {
  const parts = text.split('Lectoscan');
  e.replaceChildren(...parts.flatMap((part, i) => {
    if (!i) return [part];
    const name = document.createElement('span');
    name.translate = false;
    name.textContent = 'Lectoscan';
    return [name, part];
  }));
}

function translate() {
  document.documentElement.lang = lang;
  for (const e of document.querySelectorAll('[data-i18n]')) say(e, T(e.dataset.i18n));
  for (const e of document.querySelectorAll('[data-i18n-aria]')) e.setAttribute('aria-label', T(e.dataset.i18nAria));
  for (const e of document.querySelectorAll('[data-i18n-placeholder]')) e.placeholder = T(e.dataset.i18nPlaceholder);
  $('tokens').replaceChildren(...[
    [T('web.token.docdate'), T('pattern.docdate')], [T('web.token.sender'), T('pattern.sender')],
    [T('web.token.type'), T('pattern.type')], [T('web.token.subject'), T('pattern.subject')],
    [T('web.token.shop'), T('pattern.shop')], [T('web.token.amount'), T('pattern.amount')],
    [T('web.token.date'), T('pattern.date')], [T('web.token.nr'), T('pattern.nr')],
  ].map(([label, tag]) => {
    const b = button(label, () => {
      $('pPattern').value = ($('pPattern').value + ' {' + tag + '}').trim();
      showExample();
    });
    return b;
  }));
}

function button(label, onclick, aria) {
  const b = document.createElement('button');
  b.type = 'button';
  b.textContent = label;
  if (aria) b.setAttribute('aria-label', aria);
  b.addEventListener('click', onclick);
  return b;
}

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

// the start, also after signing in or out
async function begin() {
  clearTimeout(timer);
  st = null;
  let s;
  try {
    s = await (await fetch('/api/start')).json();
  } catch {
    timer = setTimeout(begin, 3000);
    return;
  }
  strings = s.strings;
  lang = s.lang;
  translate();
  $('pwLabel').textContent = T('web.password_choose', { n: s.min_password });
  if (s.state !== 'in') {
    show(s.state);
    return;
  }
  seen = null;
  draft = null;
  draftSeen = null;
  showDraft();
  [all, st] = await Promise.all([api('GET', 'profiles'), api('GET', 'state')]);
  picked = (all.profiles.find((p) => p.id === picked) || all.profiles.find((p) => p.active) || all.profiles[0]).id;
  show(st.paired || st.connected ? 'scan' : 'pair');
  tick();
}

function show(name) {
  view = name;
  const inside = name === 'scan' || name === 'profiles' || name === 'settings';
  for (const v of VIEWS) $('v-' + v).hidden = v !== name;
  $('nav').hidden = !inside;
  $('status').hidden = !inside;
  for (const b of $('nav').children) {
    if (b.dataset.go === name) b.setAttribute('aria-current', 'page');
    else b.removeAttribute('aria-current');
  }
  for (const n of document.querySelectorAll('.note')) n.textContent = '';
  if (name === 'scan') { closeDoc(); showProfiles(); loadDocs(); }
  if (name === 'profiles') editProfile(all.profiles.find((p) => edit && p.id === edit.id) || all.profiles[0]);
  if (name === 'settings') loadSettings();
  if (name === 'pair') startPair();
  if (name === 'login') $('pw').focus();
  if (name === 'setup') $('code').focus();
  if (st) showState();
}

// asks for the state again and again, quicker while a scan runs, never in a hidden tab
async function tick() {
  clearTimeout(timer);
  if (!document.hidden) {
    try {
      st = await api('GET', 'state');
      showState();
    } catch (e) {
      if (view === 'login' || view === 'setup') return;
      $('dot').className = 'off';
      $('statusText').textContent = e.message;
    }
  }
  timer = setTimeout(tick, st && (st.live.running || st.live.behind) ? 400 : 1500);
}
document.addEventListener('visibilitychange', () => { if (st && !document.hidden) tick(); });

function showState() {
  const live = st.live;
  const model = (st.model || 'ScanSnap').replace(/^ScanSnap /, '');
  if (!live.cancel) cancelled = null;
  const ending = live.cancel && (live.cancel.asked || live.cancel.id === cancelled);
  const between = live.cancel && live.cancel.finish;
  const endingText = between ? T('scan.finishing') : live.cancel && live.cancel.runs_out ? T('scan.runs_out') : T('scan.cancelling');
  $('dot').className = live.running || live.behind ? 'busy' : st.connected ? 'ok' : 'off';
  $('statusText').textContent = live.saving ? T('web.saving') : ending ? endingText
    : between ? T('scan.between')
    : live.running ? T('web.model_scanning', { model })
    : live.behind ? T('web.saving')
    : st.connected ? T('web.model_ready', { model }) : T('web.model_away');
  const go = $('scan');
  go.disabled = live.running || !st.connected || st.paper === false || st.draft !== null;
  $('draftMore').disabled = live.running || !st.connected || st.paper === false;
  $('draftBacks').hidden = $('backsHint').hidden = !st.one_side;
  $('draftBacks').disabled = live.running || !st.connected;
  $('draftMore').textContent = st.glass ? T('scan.next_page') : T('web.review_more');
  $('draftSave').disabled = live.running || !!draft && !draft.leaves.some((l) => l.keep);
  $('draftDrop').disabled = live.running;
  if (st.draft !== draftSeen) loadDraft();
  go.textContent = !live.running ? T('web.scan')
    : live.saving ? T('web.saving')
    : ending ? T('web.scanning')
    : live.total ? T('web.page_of', { n: Math.min(live.done + 1, live.total), total: live.total }) : T('web.scanning');
  for (const id of ['scanCancel', 'draftCancel']) {
    $(id).hidden = !live.cancel;
    $(id).disabled = !!ending;
    $(id).textContent = between ? T('collect.finish') : T('common.cancel');
  }
  const p = all.profiles.find((x) => x.id === picked);
  const to = p ? T('web.saved_to', { folder: goesTo(p) }) : '';
  $('hint').textContent = live.running ? st.rival || to
    : !st.connected ? st.text || T('common.searching')
      : st.rival ? st.rival
      : st.paper === false ? T('web.insert_paper') : to;
  $('toPair').hidden = st.paired || st.connected;
  const r = st.rescued;
  $('rescued').hidden = !r.saved && !r.left;
  const told = [r.saved ? T('web.rescued', { n: r.saved }) : '', r.left ? T('web.rescue_left', { n: r.left }) : '',
    r.cut ? T('rescue.cut') : ''].filter(Boolean).join(' ').trim();
  if ($('rescued').firstChild.textContent !== told) say($('rescued').firstChild, told);
  showWaiting();
  if (seen !== null && live.ended !== seen && !live.running) {
    if (live.error) note('note', live.error, true);
    else if (live.saved.length) note('note', T('web.saved', { name: live.saved.join(', ') }));
  }
  if (!live.running) seen = live.ended;
  if (st.last !== lastDoc && view === 'scan') loadDocs();
  if (view === 'pair' && pairStep === 'select' && st.connected) pairReady();
}

function goesTo(p) {
  const t = p.to;
  return [t.folder && p.path, t.paperless && p.format === 'pdf' && 'Paperless-ngx', t.webdav && 'WebDAV', t.s3 && 'S3'].filter(Boolean).join(', ');
}

function info(p) {
  if (p.automatic) return T('web.automatic');
  const color = { color: T('common.color'), gray: T('common.gray'), black_white: T('common.black_white'), auto: T('common.auto_color') }[p.color];
  return [color + ' ' + p.dpi, p.duplex ? T('web.both_sides') : T('profiles.info_front'), p.format === 'jpeg' ? 'JPEG' : 'PDF'].join(', ');
}

function profileButtons(box, chosen, onpick) {
  const at = [...box.children].indexOf(document.activeElement);
  box.replaceChildren(...all.profiles.map((p) => {
    const b = button('', () => onpick(p));
    b.setAttribute('aria-pressed', String(p.id === chosen));
    b.append(el('span', '', p.name), el('span', '', info(p)));
    return b;
  }));
  if (at >= 0 && box.children[at]) box.children[at].focus();
}

function showProfiles() {
  profileButtons($('pick'), picked, (p) => { picked = p.id; showProfiles(); showState(); });
}

act($('scan'), 'note', async () => {
  await api('POST', 'scan', { profile: picked, review: $('review').checked });
  closeDoc();
  await tick();
});

let cancelled = null; // the scan this page asked to cancel, until the service says so itself

for (const id of ['scanCancel', 'draftCancel']) {
  act($(id), 'note', async () => {
    const scan = st && st.live.cancel;
    if (!scan) return;
    cancelled = scan.id;
    showState();
    try {
      await api('POST', 'scan/cancel', { id: scan.id });
    } catch (e) {
      cancelled = null;
      throw e;
    }
    await tick();
  });
}

// ---- text for finished PDFs ----

let reading = null; // stops the PDF being read

$('pdfPick').addEventListener('click', () => { if (reading) reading.abort(); else $('pdfFiles').click(); });
$('pdfFiles').addEventListener('change', () => {
  const files = [...$('pdfFiles').files];
  $('pdfFiles').value = ''; // the same file can be chosen again
  makeSearchable(files);
});

// a PDF dropped anywhere on the page with the scans; elsewhere the browser must not open it instead
const holdsFiles = (e) => !!e.dataTransfer && [...e.dataTransfer.types].includes('Files');
document.addEventListener('dragover', (e) => {
  if (!holdsFiles(e)) return;
  e.preventDefault();
  $('pdfText').classList.toggle('over', view === 'scan' && !reading);
});
document.addEventListener('dragleave', (e) => { if (!e.relatedTarget) $('pdfText').classList.remove('over'); });
document.addEventListener('drop', (e) => {
  if (!holdsFiles(e)) return;
  e.preventDefault();
  $('pdfText').classList.remove('over');
  if (view === 'scan' && !draft) makeSearchable([...e.dataTransfer.files]);
});

async function makeSearchable(files) {
  if (reading || !files.length) return;
  const stop = reading = new AbortController();
  $('pdfPick').textContent = T('common.cancel');
  const told = [];
  let bad = false;
  for (const f of files) {
    note('pdfNote', [...told, T('pdf_text.reading', { name: f.name })].join('\n'), bad);
    try {
      told.push(await searchable(f, stop.signal));
    } catch (e) {
      bad = true;
      told.push(stop.signal.aborted ? T('pdf_text.stopped') : f.name + ': ' + e.message);
      if (stop.signal.aborted || !st) break;
    }
  }
  reading = null;
  $('pdfPick').textContent = T('pdf_text.button');
  note('pdfNote', told.join('\n'), bad);
}

// has the service read the file and saves what comes back; says how it went
async function searchable(file, signal) {
  let r;
  try {
    r = await fetch('/api/ocr', { method: 'POST', headers: { 'Content-Type': 'application/pdf' }, body: file, signal });
  } catch {
    throw new Error(T('web.offline'));
  }
  if (!r.ok) {
    const data = await r.json().catch(() => ({}));
    if (r.status === 401) await begin();
    throw new Error(data.error || String(r.status));
  }
  const count = (name) => Number(r.headers.get('lectoscan-pages' + name));
  const name = file.name;
  const [pages, had, n] = [count(''), count('-with-text'), count('-added')];
  if (!n) return T(had && had === pages ? 'pdf_text.had_text' : 'pdf_text.none', { name });
  const a = document.createElement('a');
  a.href = URL.createObjectURL(await r.blob());
  a.download = name.replace(/\.pdf$/i, '') + T('pdf_text.suffix') + '.pdf';
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 60000);
  return T('pdf_text.done', { name, n, pages });
}

// ---- looking at the pages before they are saved ----

// each browser remembers whether it wants to look
$('review').checked = localStorage.getItem('review') === '1';
$('review').addEventListener('change', () => localStorage.setItem('review', $('review').checked ? '1' : '0'));

async function loadDraft() {
  // changes on their way come first: their answer has the newest state
  if (unsent) return;
  draftSeen = st.draft;
  const had = draft;
  try {
    draft = st.draft === null ? null : await api('GET', 'draft');
  } catch (e) {
    draftSeen = null;
    note('note', e.message, true);
    return;
  }
  failed = false;
  if (draft) {
    draftSeen = draft.version;
    if (!had) { closeDoc(); large = 0; resetDrop(); }
    if (!had || $('draftName').value === (had.name || '')) $('draftName').value = draft.name || '';
  }
  // the button used before went with its panel: the keyboard goes on with what came instead
  const active = document.activeElement;
  const mine = active === document.body || $('v-scan').contains(active);
  showDraft();
  if (!had !== !draft && view === 'scan' && mine && (active === document.body || !active.getClientRects().length)) {
    // with the feeder empty Scan is off and takes no focus: then the profile above it
    const next = $('scan').disabled ? $('pick').querySelector('[aria-pressed=true]') : $('scan');
    (draft ? $('leaves').querySelector('.sheet') : next)?.focus();
  }
}

function showDraft() {
  $('draft').hidden = !draft;
  // the profile is chosen, the pages get the room
  $('v-scan').querySelector('.side').hidden = !!draft;
  $('recent').hidden = !!draft || !!doc;
  if (!draft) {
    $('leaves').replaceChildren();
    return;
  }
  const kept = draft.leaves.filter((l) => l.keep).length;
  const pages = kept === 1 ? T('web.one_page') : T('web.pages', { n: kept });
  $('draftCount').textContent = draft.documents > 1 ? T('web.review_split', { pages, n: draft.documents }) : pages;
  $('draftNameBox').hidden = draft.name === null;
  // the pictures stay while pages move or turn
  const old = new Map([...$('leaves').children].map((e) => [e.dataset.id, e]));
  const focus = document.activeElement && document.activeElement.dataset ? document.activeElement.dataset.key : '';
  $('leaves').replaceChildren(...draft.leaves.map((l, i) => leaf(l, i, old.get(String(l.id)))));
  const again = focus && $('leaves').querySelector(`[data-key="${focus}"]`);
  // at the first or last place the button just used is off: the page itself then
  if (again) (again.disabled ? again.closest('li').querySelector('.sheet') : again).focus();
  if (st) $('draftSave').disabled = st.live.running || !kept;
}

function leaf(l, i, old) {
  const n = i + 1;
  const li = el('li', (l.keep ? '' : 'out') + (large === l.id ? ' large' : ''));
  li.dataset.id = l.id;
  const label = T('web.page_no', { n, total: draft.leaves.length });
  let img = old && old.querySelector('img');
  if (!img) img = document.createElement('img');
  const src = `/api/draft/page/${l.id}${large === l.id ? '/large' : ''}`;
  if (img.getAttribute('src') !== src) img.src = src;
  img.alt = label;
  const sheet = button('', () => { large = large === l.id ? 0 : l.id; showDraft(); }, T('page.view') + ', ' + label);
  sheet.className = 'sheet';
  sheet.dataset.key = l.id + 'view';
  sheet.append(img);
  fit(img, l.turn);
  img.onload = () => fit(img, l.turn);
  const row = el('div', 'row');
  const tool = (key, text, name, f, off) => {
    const b = button(text, f, T(name) + ', ' + label);
    b.title = T(name);
    b.dataset.key = l.id + key;
    b.disabled = !!off;
    return b;
  };
  row.append(
    tool('back', '←', 'page.forward', () => move(i, -1), i === 0),
    tool('on', '→', 'page.backward', () => move(i, 1), n === draft.leaves.length),
    tool('turn', '↻', 'page.rotate', () => change(() => { l.turn = (l.turn + 90) % 360; })),
    button(l.keep ? T('page.drop') : T('page.keep'), () => change(() => { l.keep = !l.keep; }), (l.keep ? T('page.drop') : T('page.keep')) + ', ' + label),
  );
  row.lastChild.dataset.key = l.id + 'keep';
  li.append(sheet, el('span', 'soft small', label), row);
  return li;
}

// a page lying on its side fits into the box as well
function fit(img, turn) {
  const box = img.parentElement;
  const w = img.naturalWidth;
  const h = img.naturalHeight;
  let scale = 1;
  if (turn % 180 && w && h && box && box.clientWidth) {
    const upright = Math.min(box.clientWidth / w, box.clientHeight / h, 1);
    scale = Math.min(box.clientWidth / h, box.clientHeight / w, 1) / upright;
  }
  img.style.transform = turn ? `rotate(${turn}deg) scale(${scale})` : '';
}

function move(i, by) {
  change(() => {
    const [l] = draft.leaves.splice(i, 1);
    draft.leaves.splice(i + by, 0, l);
  });
}

// changes are kept by the service at once, one after the other
let sending = Promise.resolve();
let unsent = 0;
// a change did not arrive: what is shown is not what would be saved
let failed = false;
function change(f) {
  f();
  showDraft();
  const leaves = JSON.parse(JSON.stringify(draft.leaves));
  unsent++;
  sending = sending.then(async () => {
    try {
      const d = await api('POST', 'draft', leaves).finally(() => unsent--);
      draftSeen = d.version;
      if (!draft) return;
      if (!unsent) draft.leaves = d.leaves;
      const typed = $('draftName').value !== (draft.name || '');
      Object.assign(draft, { name: d.name, documents: d.documents, version: d.version });
      if (!typed) $('draftName').value = d.name || '';
      showDraft();
    } catch (e) {
      note('note', e.message, true);
      failed = true;
      draftSeen = null;
    }
  });
}

// waits until the service has every change; an error when one did not arrive
async function sent() {
  await sending;
  if (failed) throw new Error(T('web.review_unsent'));
}

act($('draftSave'), 'note', async () => {
  await sent();
  const name = $('draftName').value.trim();
  await api('POST', 'draft/save', { name: name === draft.name ? '' : name, version: draft.version });
  await tick();
});
act($('draftMore'), 'note', async () => {
  await sent();
  await api('POST', 'scan', { profile: picked, review: true });
  await tick();
});

act($('draftBacks'), 'note', async () => {
  await sent();
  await api('POST', 'scan', { profile: picked, review: true, backs: true });
  await tick();
});

function resetDrop() {
  $('draftDrop').dataset.sure = '';
  $('draftDrop').textContent = T('web.review_drop');
}
// the first click asks, the second throws the pages away
act($('rescuedOk'), 'note', async () => {
  await api('POST', 'rescued');
  st.rescued = { saved: 0, left: 0, cut: false };
});
act($('draftDrop'), 'note', async () => {
  if (!$('draftDrop').dataset.sure) {
    $('draftDrop').dataset.sure = '1';
    $('draftDrop').textContent = T('web.review_drop_sure');
    setTimeout(resetDrop, 5000);
    return;
  }
  await sent();
  await api('DELETE', `draft?version=${draft.version}`);
  await tick();
});

// ---- documents a server or the NAS did not take yet ----

function showWaiting() {
  const list = st.unsent;
  const now = JSON.stringify([list, sureToDrop, lang]);
  if (now === shownWaiting) return;
  shownWaiting = now;
  $('unsent').hidden = !list.length;
  const at = document.activeElement.dataset.key;
  $('unsentList').replaceChildren(...list.map((u) => {
    const row = el('div', 'doc');
    const what = el('div');
    what.append(el('div', 'strong', u.name + (u.files > 1 ? ', ' + T('recent.files', { n: u.files }) : '')),
      el('div', 'soft', T('unsent.to', { target: u.folder || u.target }) + ' \u00b7 ' + when(u.time)),
      el('div', 'bad', u.reason),
      el('div', 'soft', u.sending ? T('unsent.sending') : u.next === null ? T('unsent.user') : T('unsent.next', { when: when(u.next) })));
    const buttons = el('div');
    const add = (key, label, f, off) => {
      const b = button(label, () => {});
      b.dataset.key = key + u.id;
      b.disabled = off;
      act(b, 'note', f);
      buttons.append(b);
      return b;
    };
    add('now', T('unsent.now'), async () => { await api('POST', 'unsent/' + u.id); await tick(); }, u.sending);
    add('file', T('web.download'), async () => {
      const a = el('a');
      a.href = '/api/unsent/' + u.id;
      a.download = '';
      a.click();
    }, false);
    add('drop', sureToDrop === u.id ? T('web.review_drop_sure') : T('web.review_drop'), async () => {
      if (sureToDrop !== u.id) {
        sureToDrop = u.id;
        return;
      }
      sureToDrop = '';
      await api('DELETE', 'unsent/' + u.id);
      await tick();
    }, u.sending).classList.add('bad');
    row.append(what, buttons);
    return row;
  }));
  if (at) document.querySelector(`#unsentList [data-key="${at}"]:not(:disabled)`)?.focus();
}

// ---- recently saved ----

async function loadDocs() {
  lastDoc = st ? st.last : null;
  try {
    docs = await api('GET', 'documents');
    for (const id of chosen) if (!docs.some((d) => d.id === id)) chosen.delete(id);
    showDocs();
  } catch (e) {
    note('note', e.message, true);
  }
}

function when(secs) {
  return new Date(secs * 1000).toLocaleString(lang, { dateStyle: 'medium', timeStyle: 'short' });
}

function foundDocs() {
  const q = $('find').value.trim().toLowerCase();
  return docs.filter((d) => d.name.toLowerCase().includes(q));
}

// what is chosen and what can be done with it; only what the search shows counts
function showPicked() {
  const list = foundDocs();
  const n = list.filter((d) => chosen.has(d.id)).length;
  $('picked').hidden = !list.length;
  $('pickAll').checked = n > 0 && n === list.length;
  $('pickAll').indeterminate = n > 0 && n < list.length;
  $('pickedCount').textContent = n ? T('web.selected', { n }) : '';
  $('pickedLoad').hidden = $('pickedDelete').hidden = !n;
  $('pickedLoad').disabled = !list.some((d) => chosen.has(d.id) && d.files);
  if (!n) sureToDelete = false;
  $('pickedDelete').textContent = sureToDelete ? T('recent.delete_sure') : T('recent.delete');
  $('deleteHint').hidden = !sureToDelete;
}

function showDocs() {
  sureToDelete = false;
  showPicked();
  const list = foundDocs();
  if (!list.length) {
    $('docs').replaceChildren(el('p', 'soft', docs.length ? T('web.find_none') : T('recent.empty')));
    return;
  }
  $('docs').replaceChildren(...list.map((d) => {
    const row = el('div', 'doc');
    const pages = d.pages === 1 ? T('web.one_page') : T('web.pages', { n: d.pages });
    const text = el('div');
    text.append(el('div', 'strong', d.name), el('div', 'soft', [when(d.time), pages, d.profile].join(', ')));
    const pick = el('input');
    pick.type = 'checkbox';
    pick.checked = chosen.has(d.id);
    pick.setAttribute('aria-label', T('web.select_name', { name: d.name }));
    pick.addEventListener('change', () => {
      chosen[pick.checked ? 'add' : 'delete'](d.id);
      sureToDelete = false;
      showPicked();
    });
    const right = el('div');
    if (d.files) {
      right.append(button(T('web.view'), () => openDoc(d), T('web.view_name', { name: d.name })),
        button(T('web.download'), () => download(d), T('web.download_name', { name: d.name })));
    } else {
      right.append(el('span', 'soft', d.missing ? T('recent.missing_badge') : T('web.not_here')));
    }
    row.append(pick, text, right);
    return row;
  }));
}
$('find').addEventListener('input', showDocs);
$('pickAll').addEventListener('change', () => {
  for (const d of foundDocs()) chosen[$('pickAll').checked ? 'add' : 'delete'](d.id);
  showDocs();
});
act($('pickedLoad'), 'note', async () => {
  const list = foundDocs().filter((d) => chosen.has(d.id) && d.files);
  if (list.length === 1) {
    download(list[0]);
    return;
  }
  const zip = 'documents/zip/' + list.map((d) => d.id).join(',');
  await api('GET', zip + '/check');
  const a = el('a');
  a.href = '/api/' + zip;
  a.download = '';
  a.click();
});
act($('pickedDelete'), 'note', async () => {
  if (!sureToDelete) {
    sureToDelete = true;
    showPicked();
    return;
  }
  try {
    for (const d of foundDocs().filter((x) => chosen.has(x.id))) await api('DELETE', 'documents/' + d.id);
  } finally {
    await loadDocs();
    $('find').focus();
  }
});

function download(d) {
  for (let n = 1; n <= d.files; n++) {
    setTimeout(() => {
      const a = document.createElement('a');
      a.href = `/api/documents/${d.id}/file/${n}`;
      a.download = '';
      document.body.append(a);
      a.click();
      a.remove();
    }, (n - 1) * 400);
  }
}

function openDoc(d) {
  doc = d;
  page = 1;
  $('recent').hidden = true;
  $('viewer').hidden = false;
  $('docName').textContent = d.name;
  note('note', '');
  showPage();
  $('back').focus();
}

function closeDoc() {
  const from = doc;
  const inside = $('viewer').contains(document.activeElement);
  doc = null;
  $('recent').hidden = !!draft;
  $('viewer').hidden = true;
  // back to the button that opened it
  const row = from && inside ? foundDocs().indexOf(from) : -1;
  if (row >= 0) $('docs').children[row].querySelector('button').focus();
}

function showPage() {
  const text = T('web.page_no', { n: page, total: doc.pages });
  $('pageNo').textContent = text;
  $('prev').disabled = page <= 1;
  $('next').disabled = page >= doc.pages;
  $('noPage').hidden = true;
  $('page').hidden = false;
  $('page').alt = text;
  $('page').src = `/api/documents/${doc.id}/page/${page}`;
}
$('page').addEventListener('error', () => {
  $('page').hidden = true;
  $('noPage').hidden = false;
  $('noPage').textContent = T('web.no_preview');
});
$('back').addEventListener('click', closeDoc);
$('docLoad').addEventListener('click', () => download(doc));
function turnTo(n) {
  if (n < 1 || n > doc.pages) return;
  page = n;
  showPage();
}
$('prev').addEventListener('click', () => turnTo(page - 1));
$('next').addEventListener('click', () => turnTo(page + 1));
document.addEventListener('keydown', (e) => {
  const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
  if (!step || !doc || view !== 'scan' || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
  // the keys move the cursor in a text field and the choice in a list
  if (e.target.closest('input, select, textarea')) return;
  e.preventDefault();
  turnTo(page + step);
});

// ---- profiles ----

function editProfile(p) {
  edit = p;
  profileButtons($('profiles'), p.id, (q) => { note('pNote', ''); editProfile(q); });
  $('onPanel').hidden = !all.on_panel;
  // most scanners do not tell a profile chosen on them: this one is taken
  $('byButton').hidden = all.panel_chooses;
  $('byButtonPick').replaceChildren(...all.profiles.map((p) => new Option(p.name, p.id, p.active, p.active)));
  $('pName').value = p.name;
  $('pDpi').value = p.dpi;
  $('pColor').value = p.color;
  $('pSides').value = p.duplex ? '2' : '1';
  $('pFormat').value = p.format;
  const inside = p.folder !== null;
  $('pFolderLabel').textContent = inside ? T('web.folder_in', { folder: all.scans }) : T('web.folder');
  $('pFolder').value = inside ? p.folder : p.path;
  $('pFolder').disabled = !inside;
  $('pPattern').value = p.pattern;
  $('pOcr').checked = p.ocr;
  $('pBlank').checked = p.drop_blank;
  $('pTurn').checked = p.auto_rotate;
  $('pClean').checked = p.clean;
  $('pSplit').value = p.split;
  $('pSplitPages').value = p.split_pages;
  for (const e of $('pForm').querySelectorAll('.auto')) e.hidden = p.automatic;
  showSplit();
  $('pAuto').hidden = !p.automatic;
  fillTargets(p);
  resetDelete();
  showExample();
}

// where the profile saves: each place opens its fields
const PLACES = [['tPl', 'paperless'], ['tDav', 'webdav'], ['tS3', 's3']];

function fillTargets(p) {
  const t = p.to;
  const has = p.has || {};
  const unchanged = (on) => (on ? T('profiles.password_unchanged') : '');
  $('tFolder').checked = t.folder;
  $('tPl').checked = t.paperless;
  $('tPlUrl').value = t.paperless_url;
  $('tPlCorr').value = t.paperless_correspondent;
  $('tPlType').value = t.paperless_document_type;
  $('tPlTags').value = t.paperless_tags.join(', ');
  $('tDav').checked = t.webdav;
  $('tDavUrl').value = t.webdav_url;
  $('tDavFolder').value = t.webdav_folder;
  $('tDavUser').value = t.webdav_user;
  $('tS3').checked = t.s3;
  $('tS3Url').value = t.s3_place.url;
  $('tS3Bucket').value = t.s3_place.bucket;
  $('tS3Folder').value = t.s3_place.folder;
  $('tS3Region').value = t.s3_place.region;
  $('tS3Key').value = t.s3_place.key_id;
  for (const [id, on] of [['tPlToken', has.paperless], ['tDavPw', has.webdav], ['tS3Secret', has.s3]]) {
    $(id).value = '';
    $(id).placeholder = unchanged(on);
  }
  for (const [id] of PLACES) note(id + 'Note', '');
  showTargets();
}

function showTargets() {
  if (!edit) return;
  // Paperless-ngx takes PDFs only
  const jpeg = $('pFormat').value === 'jpeg';
  $('tPl').closest('label').hidden = jpeg;
  $('tPlBox').hidden = jpeg || !$('tPl').checked;
  $('tDavBox').hidden = !$('tDav').checked;
  $('tS3Box').hidden = !$('tS3').checked;
  const http = (on, url) => !$(on + 'Box').hidden && /^\s*http:\/\//i.test($(url).value);
  $('tHttp').hidden = !(http('tPl', 'tPlUrl') || http('tDav', 'tDavUrl') || http('tS3', 'tS3Url'));
  $('tHint').hidden = $('tPlBox').hidden && $('tDavBox').hidden && $('tS3Box').hidden;
}
for (const id of ['tPl', 'tDav', 'tS3', 'pFormat']) $(id).addEventListener('change', showTargets);
for (const id of ['tPlUrl', 'tDavUrl', 'tS3Url']) $(id).addEventListener('input', showTargets);

function profileForm() {
  const v = (id) => $(id).value.trim();
  return {
    profile: {
      id: edit.id, name: $('pName').value, dpi: Number($('pDpi').value), color: $('pColor').value,
      duplex: $('pSides').value === '2', format: $('pFormat').value,
      folder: edit.folder === null ? null : $('pFolder').value, pattern: $('pPattern').value,
      ocr: $('pOcr').checked, drop_blank: $('pBlank').checked, auto_rotate: $('pTurn').checked, clean: $('pClean').checked,
      split: $('pSplit').value, split_pages: Number($('pSplitPages').value) || 0,
      to: {
        folder: $('tFolder').checked,
        paperless: $('tPl').checked, paperless_url: v('tPlUrl'), paperless_correspondent: v('tPlCorr'),
        paperless_document_type: v('tPlType'), paperless_tags: v('tPlTags').split(',').map((x) => x.trim()).filter(Boolean),
        webdav: $('tDav').checked, webdav_url: v('tDavUrl'), webdav_user: v('tDavUser'), webdav_folder: v('tDavFolder'),
        s3: $('tS3').checked,
        s3_place: { url: v('tS3Url'), region: v('tS3Region'), bucket: v('tS3Bucket'), folder: v('tS3Folder'), key_id: v('tS3Key') },
      },
    },
    secrets: { paperless_token: v('tPlToken'), webdav_password: $('tDavPw').value, s3_secret: v('tS3Secret') },
  };
}

for (const [id, what] of PLACES) {
  act($(id + 'Check'), id + 'Note', async () => {
    note(id + 'Note', T('profiles.paperless_checking'));
    note(id + 'Note', (await api('POST', 'check', { what, ...profileForm() })).text);
  });
}

function resetDelete() {
  $('pDelete').dataset.sure = '';
  $('pDelete').textContent = edit.id ? T('profiles.delete') : T('common.cancel');
}

// the file name the pattern gives, with made-up values for what is read from the document
function showExample() {
  const d = new Date();
  const two = (x) => String(x).padStart(2, '0');
  const date = `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
  const values = {
    docdate: date, dokdatum: date, date, datum: date, nr: '1',
    time: two(d.getHours()) + '-' + two(d.getMinutes()), zeit: two(d.getHours()) + '-' + two(d.getMinutes()),
    sender: T('pattern.example_sender'), absender: T('pattern.example_sender'),
    type: T('pattern.example_type'), typ: T('pattern.example_type'),
    subject: T('pattern.example_subject'), betreff: T('pattern.example_subject'),
    amount: T('pattern.example_amount'), betrag: T('pattern.example_amount'),
    shop: T('pattern.example_shop'), haendler: T('pattern.example_shop'),
  };
  const name = $('pPattern').value.replace(/\{([a-z]+)\}/g, (m, k) => values[k] || m);
  $('pExample').textContent = T('settings.files.pattern_example', { name: name + ($('pFormat').value === 'jpeg' ? '.jpg' : '.pdf') });
}
$('pPattern').addEventListener('input', showExample);
$('pFormat').addEventListener('change', showExample);

// a JPEG is one page anyway, and the automatic profile splits by itself
function showSplit() {
  const off = edit.automatic || $('pFormat').value === 'jpeg';
  const how = $('pSplit').value;
  const hint = how === 'separator' ? T('profiles.split_separator_hint') : how === 'content' ? T('profiles.split_content_hint')
    : how !== 'off' ? T('profiles.split_hint') : '';
  $('pSplitBox').hidden = off;
  $('pSplitPagesBox').hidden = off || how !== 'pages';
  $('pSplitHint').hidden = off || !hint;
  $('pSplitHint').textContent = hint;
}
for (const id of ['pSplit', 'pFormat']) $(id).addEventListener('change', showSplit);

$('pNew').addEventListener('click', () => {
  note('pNote', '');
  editProfile({
    id: '', name: '', dpi: 300, color: 'color', duplex: true, format: 'pdf', folder: '', path: '', pattern: '{' + T('pattern.date') + '} Scan {' + T('pattern.nr') + '}',
    ocr: true, drop_blank: true, auto_rotate: true, clean: true, split: 'off', split_pages: 2, automatic: false,
    to: {
      folder: true, paperless: false, paperless_url: '', paperless_correspondent: '', paperless_document_type: '', paperless_tags: [],
      webdav: false, webdav_url: '', webdav_user: '', webdav_folder: '',
      s3: false, s3_place: { url: '', region: '', bucket: '', folder: '', key_id: '' },
    },
  });
  $('pName').focus();
});

act($('pForm'), 'pNote', async () => {
  const old = new Set(all.profiles.map((p) => p.id));
  all = await api('POST', 'profiles', profileForm());
  editProfile(all.profiles.find((p) => (edit.id ? p.id === edit.id : !old.has(p.id))));
  note('pNote', T('web.done'));
});

// the first click asks, the second deletes
act($('pDelete'), 'pNote', async () => {
  const b = $('pDelete');
  if (!edit.id) {
    editProfile(all.profiles[0]);
    return;
  }
  if (!b.dataset.sure) {
    b.dataset.sure = '1';
    b.textContent = T('web.delete_sure');
    const asked = edit;
    setTimeout(() => { if (edit === asked) resetDelete(); }, 5000);
    return;
  }
  all = await api('DELETE', 'profiles/' + encodeURIComponent(edit.id));
  if (!all.profiles.some((p) => p.id === picked)) picked = all.profiles[0].id;
  editProfile(all.profiles[0]);
});

// ---- settings ----

function fillSettings(s) {
  const w = s.switches;
  $('sModel').textContent = s.other || [s.model || 'ScanSnap', s.paired ? T('web.paired') : T('web.not_paired')].join(', ');
  $('sPair').textContent = s.paired ? T('web.pair_again') : T('setup.pair');
  const usb = [...s.usb];
  if (s.use_scanner.startsWith('usb:') && !usb.includes(s.use_scanner.slice(4))) usb.push(s.use_scanner.slice(4));
  $('sUse').replaceChildren(new Option(T('settings.scanner.use_auto'), ''), new Option(T('settings.scanner.use_wifi'), 'wifi'),
    ...usb.map((model) => new Option(T('settings.scanner.use_usb', { model }), 'usb:' + model)));
  if (s.use_scanner.startsWith('wifi:')) $('sUse').add(new Option(T('settings.scanner.use_found', { model: s.model || 'ScanSnap', ip: s.ip }), s.use_scanner));
  $('sUse').value = s.use_scanner;
  $('sUse').disabled = s.ip_fixed;
  $('sIp').value = s.ip;
  $('sIp').disabled = s.ip_fixed;
  $('sOcr').value = w.ocr;
  $('sOcr').disabled = w.ocr_fixed;
  $('sLang').value = s.language;
  $('sAir').checked = w.airscan;
  $('sAir').disabled = w.airscan_fixed;
  $('sFixed').hidden = !(s.ip_fixed || w.ocr_fixed || w.airscan_fixed);
  $('version').textContent = 'Lectoscan ' + s.version;
}

// scanners of other makers: in the network, or where SANE is there too
function fillOthers(o) {
  $('oUse').replaceChildren(new Option(T('sane.scansnap'), ''), ...o.list.map((s) => new Option(s.label, s.name)));
  $('oUse').value = o.chosen;
  $('oPaper').value = o.paper;
}

async function searchOthers(address) {
  note('oNote', T(address ? 'settings.scanner.connecting' : 'sane.searching'));
  const before = $('oUse').value;
  const o = await api('POST', 'others/search', { address });
  fillOthers(o);
  const found = o.list.filter((s) => s.name !== o.chosen);
  if (address && found.length) $('oUse').value = found[found.length - 1].name;
  else if (o.list.some((s) => s.name === before)) $('oUse').value = before;
  note('oNote', o.list.length ? T('sane.found', { n: o.list.length }) : T('sane.none'));
}

act($('oSearch'), 'oNote', () => searchOthers(''));
act($('oForm'), 'oNote', async () => {
  const address = $('oAt').value.trim();
  if (address) await searchOthers(address);
  fillOthers(await api('POST', 'others', { name: $('oUse').value, paper: $('oPaper').value }));
  $('oAt').value = '';
  note('oNote', T('settings.scanner.connecting'));
  const r = await api('POST', 'connect', {});
  note('oNote', r.text, !r.ok);
  fillSettings(await api('GET', 'settings'));
});
$('pairOther').addEventListener('click', () => { show('settings'); $('oSearch').scrollIntoView({ block: 'center' }); $('oSearch').focus(); });

// What each service asks for: a server, whom it goes to, and the name of its secret.
const PUSH = {
  ntfy: { server: 'https://ntfy.sh', to: () => T('push.topic'), token: () => T('push.token_ntfy') },
  pushover: { to: () => T('push.user_key'), token: () => T('push.app_token') },
  gotify: { server: 'https://push.example.org', token: () => T('push.token') },
  telegram: { to: () => T('push.chat'), token: () => T('push.bot_token') },
  discord: { token: () => T('push.webhook') },
};
let push = null; // the notifications as they are stored

function fillPush(r) {
  push = r;
  $('nService').value = r.push.service;
  $('nServer').value = r.push.server;
  $('nTo').value = r.push.to;
  $('nSaved').checked = r.push.saved;
  $('nToken').value = '';
  showPush();
}

function showPush() {
  const f = PUSH[$('nService').value];
  $('nFields').hidden = $('nTest').hidden = !f;
  if (!f) return;
  $('nServerRow').hidden = !f.server;
  $('nServer').placeholder = f.server || '';
  $('nToRow').hidden = !f.to;
  $('nToLabel').textContent = f.to ? f.to() : '';
  $('nTopicHint').hidden = $('nService').value !== 'ntfy';
  $('nTokenLabel').textContent = f.token();
  $('nToken').placeholder = push && push.has_token && push.push.service === $('nService').value ? T('settings.auto.unchanged') : '';
}
$('nService').addEventListener('change', showPush);

const pushForm = () => ({
  push: { service: $('nService').value, server: $('nServer').value, to: $('nTo').value, saved: $('nSaved').checked },
  token: $('nToken').value,
});

act($('nForm'), 'nNote', async () => {
  fillPush(await api('POST', 'push', pushForm()));
  note('nNote', T('web.done'));
});

act($('nTest'), 'nNote', async () => {
  await api('POST', 'push/test', pushForm());
  note('nNote', T('push.sent'));
});

act($('byButtonPick'), 'pNote', async () => {
  all = await api('POST', 'profiles/active', { id: $('byButtonPick').value });
  note('pNote', T('web.done'));
});

async function loadSettings() {
  try {
    const [s, lines, others, p] = await Promise.all([api('GET', 'settings'), api('GET', 'log'), api('GET', 'others'), api('GET', 'push')]);
    fillSettings(s);
    fillPush(p);
    fillOthers(others);
    $('log').textContent = lines.join('\n');
    $('log').scrollTop = $('log').scrollHeight;
  } catch (e) {
    note('sNote', e.message, true);
  }
}

act($('sForm'), 'sNote', async () => {
  const s = await api('POST', 'settings', {
    ip: $('sIp').value, use_scanner: $('sUse').value, language: $('sLang').value, ocr: $('sOcr').value, airscan: $('sAir').checked,
  });
  if (s.language !== lang) {
    const r = await (await fetch('/api/start')).json();
    strings = r.strings;
    lang = r.lang;
    translate();
    showPush();
  }
  fillSettings(s);
  note('sNote', T('web.done'));
});

act($('sTest'), 'sNote', async () => {
  note('sNote', T('settings.scanner.connecting'));
  const r = await api('POST', 'connect', {});
  note('sNote', r.text, !r.ok);
});
$('sPair').addEventListener('click', () => show('pair'));

act($('wForm'), 'wNote', async () => {
  if ($('wNew').value !== $('wAgain').value) throw new Error(T('web.password_differ'));
  await api('POST', 'password', { old: $('wOld').value, new: $('wNew').value });
  $('wForm').reset();
  note('wNote', T('web.password_changed'));
});
act($('logout'), 'wNote', async () => {
  await api('POST', 'logout', {});
  await begin();
});

// ---- first opening, signing in, pairing ----

act($('fSetup'), 'setupNote', async () => {
  if ($('pw1').value !== $('pw2').value) throw new Error(T('web.password_differ'));
  await api('POST', 'setup', { code: $('code').value, password: $('pw1').value });
  $('fSetup').reset();
  await begin();
});

act($('fLogin'), 'loginNote', async () => {
  const password = $('pw').value;
  $('pw').value = '';
  await api('POST', 'login', { password });
  await begin();
});

let pairInfo = {};
async function startPair() {
  pairStep = 'search';
  $('pairModel').textContent = 'ScanSnap';
  $('pairFound').textContent = T('common.searching');
  $('pairText').textContent = '';
  $('pairPwBox').hidden = true;
  $('pairGo').textContent = T('web.pair');
  $('pairGo').hidden = false;
  $('pairGo').disabled = true;
  try {
    pairInfo = await api('GET', 'pair');
  } catch (e) {
    note('pairNote', e.message, true);
    pairInfo = {};
  }
  if (view !== 'pair' || pairStep !== 'search') return;
  pairStep = 'go';
  $('pairGo').disabled = false;
  $('pairModel').textContent = pairInfo.model || 'ScanSnap';
  $('pairFound').textContent = pairInfo.found ? T('web.found_at', { ip: pairInfo.found }) : T('web.not_found');
  say($('pairText'), pairInfo.kind === 'vens_new' ? T('setup.start_ix1300')
    : pairInfo.kind === 'vens_old' ? T('setup.start_ix500') : T('web.pair_text'));
  $('pairPwBox').hidden = pairInfo.kind !== 'vens_old';
  if (!pairInfo.found) $('pairGo').textContent = T('web.search_again');
}

function pairReady() {
  pairStep = 'done';
  $('pairText').textContent = T('web.pair_done');
  $('pairGo').textContent = T('web.to_scan');
  $('pairGo').hidden = false;
}

act($('fPair'), 'pairNote', async () => {
  if (pairStep === 'done') { await begin(); show('scan'); return; }
  if (!pairInfo.found) { await startPair(); return; }
  say($('pairText'), pairInfo.confirm ? T('setup.confirm_panel') : T('setup.pairing'));
  try {
    const r = await api('POST', 'pair', { password: $('pairPw').value });
    if (r.ready || pairInfo.kind !== 'panel') {
      pairReady();
    } else {
      pairStep = 'select';
      // nothing to press here: the page goes on once Lectoscan is selected on the display
      say($('pairText'), T('web.pair_select'));
      $('pairGo').hidden = true;
    }
    await tick();
  } catch (e) {
    $('pairText').textContent = '';
    throw e;
  }
});
$('pairLater').addEventListener('click', () => show('scan'));

for (const b of $('nav').children) b.addEventListener('click', () => show(b.dataset.go));
begin();
