'use strict';

// What was read from the document before saving (date, sender, kind, subject, amount, shop; a
// business card's name, company, e-mail, phone), shared by the main and the small window: small
// fields to correct, "Reset" back to what was read, "Read again" (in another language if
// chosen). The app keeps the values with the pages (review_get / review_set / review_reset /
// review_read_again); the file name, the PDF's metadata, the receipts list and the contact
// take them.

// The fields that take a whole row; the others share one.
const WIDE_FIELDS = ['sender', 'subject', 'shop', 'name', 'company', 'email'];
// The pause in typing after which the file name follows a field (ms).
const PREVIEW_MS = 300;

// One review box. `opts.quick`: the small window (its scan's profile). `opts.pages()`: the
// document's pages now, as [id, turn] in their order. `opts.onView(view)`: called with each new
// view (its `name` is the suggested file name). `opts.languages()`: the installed text
// recognition languages [{ tag, name }] (none: no choice offered). `opts.noTitle`: the box sits
// under a title of its own. `opts.onDraw(shown)`: after each drawing.
function makeReview(box, opts) {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  // lang: the language chosen for the next reading (null: the one the document is read in)
  const st = { view: null, key: '', error: '', busy: '', shape: '', lang: null, pending: Promise.resolve() };

  const ids = () => opts.pages().map(([id]) => id);

  function take(view) {
    st.view = view;
    st.lang = null;
    st.error = '';
    draw();
    opts.onView(view);
  }

  function call(work) {
    stopPreview();
    const run = (async () => {
      try {
        take(await work());
      } catch (e) {
        st.error = typeof e === 'string' ? e : (e && e.message) || String(e);
        draw();
      }
    })();
    st.pending = run;
    return run;
  }

  // asks again when the pages or `extra` (profile, language) changed
  function refresh(extra, force) {
    const key = JSON.stringify([ids(), extra]);
    if (!force && key === st.key) return;
    st.key = key;
    st.lang = null;
    if (!ids().length) { st.view = null; draw(); return; }
    invoke('review_get', { quick: !!opts.quick, pages: ids() }).then((view) => {
      if (st.key !== key) return;
      st.view = view;
      draw();
    }, () => {});
  }

  function values() {
    const out = {};
    for (const input of box.querySelectorAll('input[data-key]')) out[input.dataset.key] = input.value;
    return out;
  }

  // While typing: the file name follows after a short pause (review_preview stores nothing and
  // checks no date or amount; that happens on change, see commit).
  let previewTimer = null;
  let previewSeq = 0;
  let previewed = false;
  function stopPreview() {
    clearTimeout(previewTimer);
    previewTimer = null;
    previewSeq++;
  }
  function schedulePreview() {
    stopPreview();
    const seq = previewSeq;
    previewTimer = setTimeout(() => {
      if (!st.view || st.busy) return;
      invoke('review_preview', { quick: !!opts.quick, pages: ids(), values: values() }).then((name) => {
        if (seq !== previewSeq || !st.view || !name) return;
        previewed = true;
        opts.onView({ ...st.view, name });
      }, () => {});
    }, PREVIEW_MS);
  }

  function commit() {
    if (!st.view || st.busy) return;
    const now = values();
    const changed = st.view.fields.some((f) => (now[f.key] ?? '') !== f.value);
    if (!changed) {
      stopPreview();
      // typed back as it was: the name as before, an earlier message goes
      if (previewed) { previewed = false; opts.onView(st.view); }
      if (st.error) { st.error = ''; draw(); }
      return;
    }
    previewed = false;
    call(() => invoke('review_set', { quick: !!opts.quick, pages: ids(), values: now }));
  }

  function reset() {
    call(() => invoke('review_reset', { quick: !!opts.quick, pages: ids() }));
  }

  async function again() {
    if (st.busy) return;
    const order = opts.pages();
    if (!order.length) return;
    const lang = st.lang ?? (st.view && st.view.language) ?? '';
    st.busy = T('review.reading', { done: 0, total: order.length });
    draw();
    const stop = await listen('review-progress', (e) => {
      if (!st.busy) return;
      st.busy = T('review.reading', e.payload);
      const s = box.querySelector('.rstate');
      if (s) s.textContent = st.busy;
    });
    try {
      await call(() => invoke('review_read_again', {
        quick: !!opts.quick, order, language: lang || null,
      }));
    } finally {
      stop();
      st.busy = '';
      draw();
    }
  }

  // Built anew only when the fields or the languages offered change: typing keeps its focus.
  function build(view, langs) {
    box.replaceChildren();
    const head = document.createElement('div');
    head.className = 'rhead';
    const title = document.createElement('span');
    title.id = box.id + 'Title';
    title.textContent = T('review.title');
    title.hidden = !!opts.noTitle;
    const resetBtn = document.createElement('button');
    resetBtn.type = 'button';
    resetBtn.className = 'link rreset';
    resetBtn.textContent = T('review.reset');
    resetBtn.onclick = reset;
    head.append(title, resetBtn);
    box.setAttribute('role', 'group');
    box.setAttribute('aria-labelledby', title.id);
    const grid = document.createElement('div');
    grid.className = 'rgrid';
    for (const f of view.fields) {
      const label = document.createElement('label');
      label.className = 'rfield' + (WIDE_FIELDS.includes(f.key) ? ' wide' : '');
      const name = document.createElement('span');
      name.textContent = f.label;
      const input = document.createElement('input');
      input.type = f.key === 'email' ? 'email' : 'text';
      input.className = 'input';
      input.spellcheck = false;
      input.dataset.key = f.key;
      if (f.key === 'date') input.placeholder = T('review.date_hint');
      input.onchange = commit;
      input.oninput = schedulePreview;
      input.onkeydown = (e) => {
        if (e.key === 'Enter') { e.preventDefault(); commit(); }
        if (e.key === 'Escape') {
          // back to the value before typing, and the name with it
          const now = st.view && st.view.fields.find((x) => x.key === f.key);
          if (now && input.value !== now.value) { e.stopPropagation(); input.value = now.value; schedulePreview(); }
        }
      };
      label.append(name, input);
      grid.append(label);
    }
    const row = document.createElement('div');
    row.className = 'ragain';
    if (langs.length) {
      const sel = document.createElement('select');
      sel.className = 'input';
      sel.dataset.lang = '1';
      sel.setAttribute('aria-label', T('review.language'));
      sel.onchange = () => { st.lang = sel.value; };
      const auto = document.createElement('option');
      auto.value = '';
      auto.textContent = T('review.language_auto');
      sel.append(auto);
      for (const l of langs) {
        const o = document.createElement('option');
        o.value = l.tag;
        o.textContent = l.name;
        sel.append(o);
      }
      row.append(sel);
    }
    const againBtn = document.createElement('button');
    againBtn.type = 'button';
    againBtn.className = 'pill ghost ragainbtn';
    againBtn.textContent = T('review.read_again');
    againBtn.onclick = again;
    const state = document.createElement('span');
    state.className = 'rstate muted';
    state.setAttribute('role', 'status');
    row.append(againBtn, state);
    const err = document.createElement('div');
    err.className = 'err rerr';
    err.setAttribute('role', 'alert');
    box.append(head, grid, row, err);
  }

  function draw() {
    const view = st.view;
    box.hidden = !view || !view.fields.length;
    if (opts.onDraw) opts.onDraw(!box.hidden);
    if (box.hidden) return;
    const langs = (opts.languages && opts.languages()) || [];
    const shape = JSON.stringify([view.fields.map((f) => f.key), langs.map((l) => l.tag), I18N.lang]);
    if (shape !== st.shape) { st.shape = shape; build(view, langs); }
    for (const f of view.fields) {
      const input = box.querySelector(`input[data-key="${f.key}"]`);
      if (!input) continue;
      if (document.activeElement !== input) input.value = f.value;
      const label = input.closest('label');
      label.classList.toggle('edited', f.edited);
      // what was read, to compare with the correction
      input.title = f.edited ? T('review.read_as', { value: f.read || T('review.read_nothing') }) : '';
      input.disabled = !!st.busy;
    }
    const sel = box.querySelector('select[data-lang]');
    if (sel && document.activeElement !== sel) sel.value = st.lang ?? view.language ?? '';
    if (sel) sel.disabled = !!st.busy;
    const resetBtn = box.querySelector('.rreset');
    resetBtn.style.visibility = view.edited ? 'visible' : 'hidden';
    // under a title of its own (small window): the row only for "Reset"
    box.querySelector('.rhead').hidden = !!opts.noTitle && !view.edited;
    resetBtn.disabled = !view.edited || !!st.busy;
    box.querySelector('.ragainbtn').disabled = !!st.busy;
    box.querySelector('.rstate').textContent = st.busy;
    const err = box.querySelector('.rerr');
    err.textContent = st.error;
    err.hidden = !st.error;
  }

  return {
    refresh,
    draw,
    // a field typed into and not taken yet is taken; resolves once the app has it (before saving)
    settle() {
      if (box.contains(document.activeElement) && document.activeElement.dataset.key) commit();
      return st.pending;
    },
    get view() { return st.view; },
    get busy() { return !!st.busy; },
  };
}

// The hints about pages (see the app's page_marks), kept by page id; `blank` is the window's own:
// a blank page that stays in the document.
function makeMarks(onChange) {
  const { invoke } = window.__TAURI__.core;
  const known = new Map();
  const asked = new Set();
  return {
    // asks for the pages not known yet
    load(ids) {
      const missing = ids.filter((id) => !known.has(id) && !asked.has(id));
      if (!missing.length) return;
      for (const id of missing) asked.add(id);
      invoke('page_marks', { ids: missing }).then((list) => {
        for (const id of missing) known.set(id, []);
        for (const m of list) known.set(m.id, m.marks);
        onChange();
      }, () => { for (const id of missing) asked.delete(id); });
    },
    // the hints about page `p` ({ id, blank }), `kept`: it stays in the document
    of(p, kept) {
      const list = [...(known.get(p.id) || [])];
      if (p.blank && kept) list.unshift({ key: 'blank', text: T('mark.blank') });
      return list;
    },
  };
}
