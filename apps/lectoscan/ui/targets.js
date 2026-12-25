'use strict';

// Where a profile saves (its targets: folders, Paperless-ngx, WebDAV and S3), shared by the main and the
// small window: the checkboxes before saving when a profile asks where to save after the scan.

// a folder by its last part (the whole path for a drive)
function shortFolder(f) {
  const parts = (f || '').split(/[\\/]/).filter(Boolean);
  return parts.pop() || f;
}

// a target as the windows name it
function targetName(t) {
  if (t.kind === 'paperless') return T('targets.paperless');
  if (t.kind === 'webdav') return T('targets.webdav');
  if (t.kind === 's3') return T('targets.s3');
  return shortFolder(t.path);
}

// one target compared with another: Paperless-ngx, WebDAV, S3, or a folder written alike (without a
// separator at the end, in any case)
function sameTarget(a, b) {
  const norm = (f) => (f || '').replace(/[\\/]+$/, '').toLowerCase();
  return a.kind === b.kind && (a.kind !== 'folder' || norm(a.path) === norm(b.path));
}

// The checkboxes before saving: `offer` as the app's `target_choices` gives it, `picked` the
// user's ticks (a Map by target), `extra` folders chosen with "Choose folder …" (ticked).
// Calls `onChange` when a tick changes; returns the targets ticked, in order.
function renderTargetList(box, offer, picked, extra, onChange) {
  box.replaceChildren();
  const all = offer.map((c) => ({ ...c }));
  for (const f of extra) {
    const t = { kind: 'folder', path: f };
    if (!all.some((c) => sameTarget(c.target, t))) all.push({ target: t, name: shortFolder(f), path: f, on: true, own: false });
  }
  const chosen = [];
  all.forEach((c, i) => {
    const key = JSON.stringify(c.target);
    const on = picked.has(key) ? picked.get(key) : c.on;
    const l = document.createElement('label');
    l.className = 'check';
    const input = document.createElement('input');
    input.type = 'checkbox';
    input.checked = on;
    input.id = `${box.id}T${i}`;
    input.onchange = () => { picked.set(key, input.checked); onChange(); };
    const text = document.createElement('span');
    const name = document.createElement('b');
    name.textContent = c.name;
    text.append(name);
    if (c.path) {
      const small = document.createElement('small');
      small.textContent = c.path;
      text.append(small);
      l.title = c.path;
    }
    l.append(input, text);
    box.append(l);
    if (on) chosen.push(c.target);
  });
  return chosen;
}
