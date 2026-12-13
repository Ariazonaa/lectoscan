// Tiny CDP driver for WebView2 pages: node cdp.mjs <port> <steps.json>
// steps: [{"page":"index.html"}, {"eval":"js"}, {"click":"#id"}, {"wait":ms},
//         {"until":"js expr", "timeout":ms}, {"shot":"file.png"}, {"log":"text"},
//         {"cdp":"Domain.method", "params":{...}} (any DevTools command, e.g. a fixed viewport)]
import { readFileSync, writeFileSync } from 'node:fs';
const [port, file] = process.argv.slice(2);
const steps = JSON.parse(readFileSync(file, 'utf8'));
let ws, id = 0; const pending = new Map();
async function attach(match) {
  for (let t = 0; t < 60; t++) {
    const list = await fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json()).catch(() => []);
    const p = list.find((x) => x.type === 'page' && (match.startsWith('=') ? x.url === match.slice(1) : x.url.includes(match)));
    if (p) {
      if (ws) ws.close();
      ws = new WebSocket(p.webSocketDebuggerUrl);
      ws.onmessage = (m) => { const d = JSON.parse(m.data); if (pending.has(d.id)) { pending.get(d.id)(d); pending.delete(d.id); } };
      await new Promise((r) => (ws.onopen = r));
      return;
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error('no page ' + match);
}
function send(method, params = {}) {
  return new Promise((r) => { const i = ++id; pending.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
}
async function ev(expr) {
  const r = await send('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true });
  if (r.result?.exceptionDetails) return 'EXCEPTION: ' + JSON.stringify(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text);
  return r.result?.result?.value;
}
for (const s of steps) {
  if (s.page) await attach(s.page);
  else if (s.eval) console.log('eval:', JSON.stringify(await ev(s.eval)));
  else if (s.click) console.log('click', s.click, JSON.stringify(await ev(`(() => { const e = document.querySelector(${JSON.stringify(s.click)}); if (!e) return 'missing'; if (e.disabled) return 'disabled'; e.click(); return 'ok'; })()`)));
  else if (s.wait) await new Promise((r) => setTimeout(r, s.wait));
  else if (s.until) {
    const end = Date.now() + (s.timeout || 15000); let v;
    while (Date.now() < end && !(v = await ev(s.until))) await new Promise((r) => setTimeout(r, 250));
    console.log('until', s.until, v ? 'ok' : 'TIMEOUT');
  } else if (s.shot) {
    const r = await send('Page.captureScreenshot', { format: 'png' });
    writeFileSync(s.shot, Buffer.from(r.result.data, 'base64')); console.log('shot', s.shot);
  } else if (s.cdp) {
    const r = await send(s.cdp, s.params || {});
    console.log('cdp', s.cdp, r.error ? 'ERROR ' + JSON.stringify(r.error) : 'ok');
  } else if (s.log) console.log('---', s.log);
}
ws?.close();
