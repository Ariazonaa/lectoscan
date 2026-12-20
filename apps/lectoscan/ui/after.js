'use strict';

// After saving (small window, main window, recently saved): buttons that hand a saved document
// on, like ScanSnap Home's Quick Menu, and the question before printing (asked on every click,
// never printed without it). `pages`: how many pages printing takes; `run(action)` asks the app
// (`show_folder`, `open_with`, `email`, `print`) and returns its promise. `opts.folder`: offer
// "Show in folder" (the recently saved list has its own); `opts.cls`: the buttons' class;
// `opts.askPrint`: ask about printing at once (the profile prints after saving). Returns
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
  const go = async (action, b) => {
    msg.hidden = true;
    if (b) b.disabled = true;
    try {
      await run(action);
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
  question.textContent = T('after.print_ask', { pages: pages === 1 ? T('pages.one') : T('pages.many', { n: pages }) });
  ask.append(question);
  const yes = button(ask, T('after.print'), 'white', (b) => { ask.hidden = true; go('print', b); print.focus(); });
  button(ask, T('common.cancel'), 'outline', () => { ask.hidden = true; print.focus(); });
  function showAsk() {
    ask.hidden = false;
    yes.focus();
  }
  box.append(row, ask, msg);
  if (o.askPrint) showAsk();
  return { fail };
}
