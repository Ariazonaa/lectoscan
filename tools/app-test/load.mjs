// Load test of a running test build (see README.md): scan-and-save cycles in the main window,
// closing and reopening the window every few cycles, measuring the private memory of the app and
// its WebView2 processes.
//   node load.mjs <port> <pid> <exe> [--cycles 200] [--reopen 5] [--measure 20] [--no-scan]
//                 [--close-while-scanning]
// <pid> is the test app's process, <exe> its program: started again (with the same environment),
// it opens the main window of the running app (single instance). --no-scan only opens and closes
// the window; --close-while-scanning closes it in the middle of a slow scan and expects the pages
// in the reopened window. Prints one JSON line per measurement, then a summary.
import { spawn, execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const args = process.argv.slice(2);
const [port, pid, exe] = args;
if (!exe) {
  console.error('usage: node load.mjs <port> <pid> <exe> [--cycles n] [--reopen n] [--measure n] [--no-scan] [--close-while-scanning]');
  process.exit(2);
}
const opt = (name, dflt) => { const i = args.indexOf(name); return i < 0 ? dflt : Number(args[i + 1]); };
const cycles = opt('--cycles', 200);
const reopenEvery = opt('--reopen', 5);
const measureEvery = opt('--measure', 20);
const scanning = !args.includes('--no-scan');
const closeWhileScanning = args.includes('--close-while-scanning');
const here = dirname(fileURLToPath(import.meta.url));
const MAIN = 'http://tauri.localhost/';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let ws = null, id = 0;
const pending = new Map();

async function targets() {
  return fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json()).catch(() => []);
}

async function attach() {
  for (let t = 0; t < 120; t++) {
    const p = (await targets()).find((x) => x.type === 'page' && x.url === MAIN);
    if (p) {
      ws = new WebSocket(p.webSocketDebuggerUrl);
      ws.onmessage = (m) => { const d = JSON.parse(m.data); if (pending.has(d.id)) { pending.get(d.id)(d); pending.delete(d.id); } };
      ws.onclose = () => { for (const r of pending.values()) r({ closed: true }); pending.clear(); };
      await new Promise((r) => (ws.onopen = r));
      return;
    }
    await sleep(250);
  }
  throw new Error('main window not found');
}

function send(method, params = {}) {
  return new Promise((r) => { const i = ++id; pending.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
}

async function ev(expr) {
  const r = await send('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true });
  if (r.closed) throw new Error('window closed');
  if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text);
  return r.result?.result?.value;
}

async function until(expr, timeout = 60000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    try { if (await ev(expr)) return; } catch { /* page still loading */ }
    await sleep(100);
  }
  throw new Error('timeout: ' + expr + ' (pages: ' + (await ev('ui.pages.length').catch(() => '?')) + ')');
}

function ps(...a) {
  return execFileSync('pwsh', ['-NoProfile', '-File', join(here, 'proc.ps1'), ...a], { encoding: 'utf8' }).trim();
}

function measure(cycle) {
  const m = JSON.parse(ps('mem', pid));
  console.log(JSON.stringify({ cycle, ...m }));
  return m;
}

const fake = (action, n) => ev(`window.__TAURI__.core.invoke('dev_fake', { action: '${action}', n: ${n}, text: '' })`);

async function ready() {
  await until("typeof ui !== 'undefined' && document.readyState === 'complete' && ui.view === 'main' && ui.conn.state === 'connected' && !ui.busy && !ui.saving");
}

async function close() {
  ws.close();
  ps('close', pid);
  const end = Date.now() + 20000;
  while ((await targets()).some((x) => x.type === 'page' && x.url === MAIN)) {
    if (Date.now() > end) throw new Error('main window did not close');
    await sleep(200);
  }
}

async function open() {
  await sleep(300);
  spawn(exe, [], { detached: true, stdio: 'ignore' }).unref();
  await attach();
}

async function save() {
  await until("!document.getElementById('saveBtn').disabled");
  await ev("ui.saved = ''; document.getElementById('saveBtn').click()");
  await until('!ui.saving && ui.pages.length === 0 && !!ui.saved');
}

// Closes the window while a slow scan of three sheets runs; the reopened window must show them.
async function closeDuringScan() {
  await fake('pages', 3);
  await fake('slow', 700);
  await ev("document.getElementById('scanBtn').click()");
  await until('ui.busy || ui.conn.scanning', 5000);
  await sleep(500);
  await close();
  await sleep(3000); // the scan ends while the window is closed
  await open();
  await until("typeof ui !== 'undefined' && document.readyState === 'complete' && ui.view === 'main'");
  await until('ui.pages.length === 6', 15000);
  await fake('slow', 0);
  await ready();
  await save();
  return 6;
}

await attach();
await ready();
const samples = [measure(0)];
let pages = 0, reopened = 0;
const started = Date.now();
for (let c = 1; c <= cycles; c++) {
  if (c > 1 && (c - 1) % reopenEvery === 0) {
    if (closeWhileScanning && scanning) {
      pages += await closeDuringScan();
    } else {
      await close();
      await open();
    }
    await ready();
    reopened++;
  }
  if (scanning) {
    const sheets = 1 + (c % 5);
    await fake('pages', sheets);
    await ev("document.getElementById('scanBtn').click()");
    await until(`!ui.busy && ui.pages.length === ${sheets * 2}`);
    await save();
    pages += sheets * 2;
  }
  if (c % measureEvery === 0) samples.push(measure(c));
}
const first = samples[1] || samples[0], last = samples[samples.length - 1];
console.log(JSON.stringify({
  summary: true, cycles, pages, reopened, seconds: Math.round((Date.now() - started) / 1000),
  growth_mb: { app: +(last.app - first.app).toFixed(1), webview: +(last.webview - first.webview).toFixed(1), total: +(last.total - first.total).toFixed(1) },
}));
ws.close();
