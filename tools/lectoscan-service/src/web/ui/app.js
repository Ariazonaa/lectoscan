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
let page = 1;
let edit = null; // the profile in the form
let seen = null; // scans ended, as last seen
let lastDoc = null;
let timer = 0;
let pairStep = '';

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
  el.addEventListener(form ? 'submit' : 'click', async (ev) => {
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

function translate() {
  document.documentElement.lang = lang;
  for (const e of document.querySelectorAll('[data-i18n]')) e.textContent = T(e.dataset.i18n);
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
  timer = setTimeout(tick, st && st.live.running ? 400 : 1500);
}
document.addEventListener('visibilitychange', () => { if (st && !document.hidden) tick(); });

function showState() {
  const live = st.live;
  const model = (st.model || 'ScanSnap').replace(/^ScanSnap /, '');
  $('dot').className = live.running ? 'busy' : st.connected ? 'ok' : 'off';
  $('statusText').textContent = live.running ? T('web.model_scanning', { model })
    : st.connected ? T('web.model_ready', { model }) : T('web.model_away');
  const go = $('scan');
  go.disabled = live.running || !st.connected || st.paper === false;
  go.textContent = !live.running ? T('web.scan')
    : live.total ? T('web.page_of', { n: Math.min(live.done + 1, live.total), total: live.total }) : T('web.scanning');
  const p = all.profiles.find((x) => x.id === picked);
  const to = p ? T('web.saved_to', { folder: p.path }) : '';
  $('hint').textContent = live.running ? to
    : !st.connected ? st.text || T('common.searching')
      : st.paper === false ? T('web.insert_paper') : to;
  $('toPair').hidden = st.paired || st.connected;
  if (seen !== null && live.ended !== seen && !live.running) {
    if (live.error) note('note', live.error, true);
    else if (live.saved.length) note('note', T('web.saved', { name: live.saved.join(', ') }));
  }
  if (!live.running) seen = live.ended;
  if (st.last !== lastDoc && view === 'scan') loadDocs();
  if (view === 'pair' && pairStep === 'select' && st.connected) pairReady();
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
  await api('POST', 'scan', { profile: picked });
  closeDoc();
  await tick();
});

// ---- recently saved ----

async function loadDocs() {
  lastDoc = st ? st.last : null;
  try {
    docs = await api('GET', 'documents');
    showDocs();
  } catch (e) {
    note('note', e.message, true);
  }
}

function when(secs) {
  return new Date(secs * 1000).toLocaleString(lang, { dateStyle: 'medium', timeStyle: 'short' });
}

function showDocs() {
  const q = $('find').value.trim().toLowerCase();
  const list = docs.filter((d) => d.name.toLowerCase().includes(q));
  if (!list.length) {
    $('docs').replaceChildren(el('p', 'soft', docs.length ? T('web.find_none') : T('recent.empty')));
    return;
  }
  $('docs').replaceChildren(...list.map((d) => {
    const row = el('div', 'doc');
    const pages = d.pages === 1 ? T('web.one_page') : T('web.pages', { n: d.pages });
    const text = el('div');
    text.append(el('div', 'strong', d.name), el('div', 'soft', [when(d.time), pages, d.profile].join(', ')));
    const right = el('div');
    if (d.files) {
      right.append(button(T('web.view'), () => openDoc(d), T('web.view_name', { name: d.name })),
        button(T('web.download'), () => download(d), T('web.download_name', { name: d.name })));
    } else {
      right.append(el('span', 'soft', d.missing ? T('recent.missing_badge') : T('web.not_here')));
    }
    row.append(text, right);
    return row;
  }));
}
$('find').addEventListener('input', showDocs);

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
  doc = null;
  $('recent').hidden = false;
  $('viewer').hidden = true;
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
$('prev').addEventListener('click', () => { page--; showPage(); });
$('next').addEventListener('click', () => { page++; showPage(); });

// ---- profiles ----

function editProfile(p) {
  edit = p;
  profileButtons($('profiles'), p.id, (q) => { note('pNote', ''); editProfile(q); });
  $('onPanel').hidden = !all.on_panel;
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
  for (const e of $('pForm').querySelectorAll('.auto')) e.hidden = p.automatic;
  $('pAuto').hidden = !p.automatic;
  const also = [p.paperless && 'Paperless-ngx', p.webdav && 'WebDAV', p.s3 && 'S3'].filter(Boolean);
  $('pAlso').hidden = !also.length;
  $('pAlso').textContent = T('web.also_to', { where: also.join(', ') });
  resetDelete();
  showExample();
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

$('pNew').addEventListener('click', () => {
  note('pNote', '');
  editProfile({
    id: '', name: '', dpi: 300, color: 'color', duplex: true, format: 'pdf', folder: '', path: '', pattern: '{' + T('pattern.date') + '} Scan {' + T('pattern.nr') + '}',
    ocr: true, drop_blank: true, auto_rotate: true, clean: true, automatic: false,
  });
  $('pName').focus();
});

act($('pForm'), 'pNote', async () => {
  const old = new Set(all.profiles.map((p) => p.id));
  all = await api('POST', 'profiles', {
    id: edit.id, name: $('pName').value, dpi: Number($('pDpi').value), color: $('pColor').value,
    duplex: $('pSides').value === '2', format: $('pFormat').value,
    folder: edit.folder === null ? null : $('pFolder').value, pattern: $('pPattern').value,
    ocr: $('pOcr').checked, drop_blank: $('pBlank').checked, auto_rotate: $('pTurn').checked, clean: $('pClean').checked,
  });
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
  $('sModel').textContent = [s.model || 'ScanSnap', s.paired ? T('web.paired') : T('web.not_paired')].join(', ');
  $('sPair').textContent = s.paired ? T('web.pair_again') : T('setup.pair');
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

async function loadSettings() {
  try {
    const [s, lines] = await Promise.all([api('GET', 'settings'), api('GET', 'log')]);
    fillSettings(s);
    $('log').textContent = lines.join('\n');
    $('log').scrollTop = $('log').scrollHeight;
  } catch (e) {
    note('sNote', e.message, true);
  }
}

act($('sForm'), 'sNote', async () => {
  const s = await api('POST', 'settings', {
    ip: $('sIp').value, language: $('sLang').value, ocr: $('sOcr').value, airscan: $('sAir').checked,
  });
  if (s.language !== lang) {
    const r = await (await fetch('/api/start')).json();
    strings = r.strings;
    lang = r.lang;
    translate();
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
  $('pairText').textContent = pairInfo.kind === 'vens_new' ? T('setup.start_ix1300')
    : pairInfo.kind === 'vens_old' ? T('setup.start_ix500') : T('web.pair_text');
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
  $('pairText').textContent = pairInfo.confirm ? T('setup.confirm_panel') : T('setup.pairing');
  try {
    const r = await api('POST', 'pair', { password: $('pairPw').value });
    if (r.ready || pairInfo.kind !== 'panel') {
      pairReady();
    } else {
      pairStep = 'select';
      // nothing to press here: the page goes on once Lectoscan is selected on the display
      $('pairText').textContent = T('web.pair_select');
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
