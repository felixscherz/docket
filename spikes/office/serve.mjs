// Spike (docs/spikes/office.md): docket as a retro office. Runs `dk watch` and passes its lines to the page as
// server-sent events; `dk session read` gives what a session last said. Read-only, no dependencies.
//
//   node spikes/office/serve.mjs [--port 7767] [--demo] [--open]
//
// `dk` is found on PATH (or $DK) and uses this process's DOCKET_STATE_DIR, so run it where `dk` works.
import { spawn, execFile } from 'node:child_process';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { createInterface } from 'node:readline';
import { demo } from './demo.mjs';

const args = process.argv.slice(2);
const has = (f) => args.includes(f);
const port = Number(args[args.indexOf('--port') + 1] && has('--port') ? args[args.indexOf('--port') + 1] : 7767);
const DK = process.env.DK || 'dk';
const FILES = {
  '/': ['index.html', 'text/html; charset=utf-8'],
  '/office.js': ['office.js', 'text/javascript; charset=utf-8'],
  '/sprites.js': ['sprites.js', 'text/javascript; charset=utf-8'],
};

const clients = new Set();
let snapshot = null; // the last snapshot line, for a page that connects later
let down = null; // why there is no stream, or null
let watching = null;
let stopping = false;

const send = (line) => { for (const c of clients) c.write(`data: ${line}\n\n`); };

function onLine(line) {
  let m;
  try { m = JSON.parse(line); } catch { return; }
  if (m.type === 'snapshot') { snapshot = m; down = null; }
  send(line);
}

function watch() {
  let err = '';
  let ended = false;
  watching = spawn(DK, ['watch'], { stdio: ['ignore', 'pipe', 'pipe'] });
  createInterface({ input: watching.stdout }).on('line', onLine);
  watching.stderr.on('data', (d) => { err = (err + d).slice(-500); });
  const again = (why) => {
    if (ended || stopping) return;
    ended = true;
    down = why.trim() || 'dk watch ended';
    send(JSON.stringify({ type: 'down', message: down }));
    setTimeout(watch, 2000);
  };
  watching.on('error', (e) => again(`cannot run ${DK}: ${e.message}`));
  watching.on('close', () => again(err));
}

// Only sessions of the last snapshot can be read, so the page cannot pass anything else to `dk`.
function known(id) {
  const s = snapshot?.snapshot;
  if (!s) return false;
  const spaces = [...s.bots, ...s.projects, ...s.projects.flatMap((p) => p.workspaces)];
  return spaces.some((x) => (x.sessions || []).some((y) => y.id === id));
}

const demoSays = has('--demo') ? demo(onLine) : null;
if (!demoSays) watch();

const server = createServer(async (req, res) => {
  const hosts = [`127.0.0.1:${port}`, `localhost:${port}`];
  if (!hosts.includes(req.headers.host)) { res.writeHead(403).end('wrong Host\n'); return; }
  const url = new URL(req.url, 'http://localhost');
  if (url.pathname === '/events') {
    res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store' });
    if (snapshot) res.write(`data: ${JSON.stringify(snapshot)}\n\n`);
    if (down) res.write(`data: ${JSON.stringify({ type: 'down', message: down })}\n\n`);
    clients.add(res);
    req.on('close', () => clients.delete(res));
    return;
  }
  if (url.pathname === '/read') {
    const id = url.searchParams.get('id');
    const reply = (code, v) => res.writeHead(code, { 'content-type': 'application/json' }).end(JSON.stringify(v));
    if (!known(id)) { reply(404, { error: 'no such session' }); return; }
    if (demoSays) { reply(200, { text: demoSays(id) }); return; }
    execFile(DK, ['session', 'read', id], { timeout: 5000, maxBuffer: 8 << 20 }, (e, out, err) => {
      if (e) reply(200, { error: err.trim() || e.message });
      else reply(200, { text: out.trim() });
    });
    return;
  }
  const f = FILES[url.pathname];
  if (!f) { res.writeHead(404).end('not found\n'); return; }
  res.writeHead(200, { 'content-type': f[1], 'cache-control': 'no-store' });
  res.end(await readFile(new URL(f[0], import.meta.url)));
});
server.listen(port, '127.0.0.1', () => {
  const url = `http://127.0.0.1:${port}/`;
  console.log(`office on ${url}${demoSays ? ' (demo data)' : ''}`);
  if (has('--open')) spawn(process.platform === 'darwin' ? 'open' : 'xdg-open', [url], { stdio: 'ignore' });
});

for (const sig of ['SIGINT', 'SIGTERM']) {
  process.on(sig, () => { stopping = true; watching?.kill(); process.exit(0); });
}
