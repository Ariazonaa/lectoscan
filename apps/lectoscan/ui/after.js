'use strict';

// After saving (small window, main window, recently saved): buttons that hand a saved document
// on, like ScanSnap Home's Quick Menu, and the question before printing (asked on every click,
// never printed without it). `pages`: how many pages printing takes; `run(action)` asks the app
// (`show_folder`, `open_with`, `email`, `print`) and returns its promise. `opts.folder`: offer
// "Show in folder" (the recently saved list has its own); `opts.cls`: the buttons' class;
// `opts.askPrint`: ask about printing at once (the profile prints after saving): `{ pages, run,
// answered }`, how many pages that is, what prints them and what is told either way. Returns
// `fail(text)`, which shows an error below the buttons (an action that ran without a click).
function drawAfter(box, pages, run, opts) {
  const o = opts || {};
  box.replaceChildren();
  box.hidden = false;
  const row = document.createElement('div');
  row.className = 'afterrow';
  const ask = document.createElement('div');
  ask.className = 'afterask';
  ask.hidden = true;
  const msg = document.createElement('div');
  msg.className = 'err';
  msg.setAttribute('role', 'alert');
  msg.hidden = true;
  const fail = (text) => {
    msg.textContent = String(text);
    msg.hidden = false;
  };
  const go = async (action, b, special) => {
    msg.hidden = true;
    if (b) b.disabled = true;
    try {
      await (special ? special() : run(action));
    } catch (e) {
      fail(e);
    } finally {
      if (b) b.disabled = false;
    }
  };
  const button = (parent, text, cls, onclick) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = cls;
    b.textContent = text;
    b.onclick = () => onclick(b);
    parent.append(b);
    return b;
  };
  const cls = o.cls || 'link';
  if (o.folder !== false) button(row, T('recent.show_folder'), cls, (b) => go('show_folder', b));
  button(row, T('after.open_with'), cls, (b) => go('open_with', b));
  button(row, T('after.email'), cls, (b) => go('email', b));
  const print = button(row, T('after.print'), cls, () => showAsk());
  const question = document.createElement('span');
  ask.append(question);
  let first = o.askPrint || null;
  const close = () => {
    ask.hidden = true;
    const was = first;
    first = null;
    if (was && was.answered) was.answered();
    print.focus();
    return was;
  };
  const yes = button(ask, T('after.print'), 'white', (b) => { const was = close(); go('print', b, was && was.run); });
  button(ask, T('common.cancel'), 'outline', close);
  function showAsk() {
    const n = first ? first.pages : pages;
    question.textContent = T('after.print_ask', { pages: n === 1 ? T('pages.one') : T('pages.many', { n }) });
    ask.hidden = false;
    yes.focus();
  }
  box.append(row, ask, msg);
  if (o.askPrint) showAsk();
  return { fail };
}
