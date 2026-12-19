// Spike: can a fork made in the source's agent process move to a process of its own?
// The spaces spec designs forks as: session/fork in the source's process, session/close of the fork there,
// session/load of the fork in a new process. Also: forking a stopped session (load the source in a temporary
// process only to fork it).
// Speaks raw ACP v1 (NDJSON JSON-RPC over stdio).
// Usage: node fork-handover.mjs <workdir> <command> [args...]   e.g. node fork-handover.mjs /tmp/ws opencode acp
import { spawn } from 'node:child_process';
import readline from 'node:readline';

const [workdir, cmd, ...args] = process.argv.slice(2);

function startAgent(name) {
  const proc = spawn(cmd, args, { cwd: workdir, stdio: ['pipe', 'pipe', 'ignore'] });
  let nextId = 1;
  const pending = new Map();
  const text = new Map();
  const replayed = new Map(); // sessionId -> number of session/update notifications while loading
  let loading = null;
  readline.createInterface({ input: proc.stdout }).on('line', (line) => {
    let msg;
    try { msg = JSON.parse(line); } catch { return; }
    if (msg.id !== undefined && !msg.method) {
      const p = pending.get(msg.id); pending.delete(msg.id);
      return msg.error ? p?.reject(new Error(JSON.stringify(msg.error))) : p?.resolve(msg.result);
    }
    if (msg.method === 'session/update') {
      const sid = msg.params.sessionId;
      if (loading === sid) replayed.set(sid, (replayed.get(sid) ?? 0) + 1);
      const u = msg.params.update;
      if (u.sessionUpdate === 'agent_message_chunk' && u.content?.type === 'text') {
        text.set(sid, (text.get(sid) ?? '') + u.content.text);
      }
      return;
    }
    if (msg.method === 'session/request_permission') {
      const opt = msg.params.options.find((o) => o.kind?.startsWith('allow')) ?? msg.params.options[0];
      proc.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { outcome: { outcome: 'selected', optionId: opt.optionId } } }) + '\n');
      return;
    }
    if (msg.id !== undefined && msg.method) {
      proc.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, error: { code: -32601, message: 'not supported' } }) + '\n');
    }
  });
  const request = (method, params) => {
    const id = nextId++;
    proc.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
    return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
  };
  return {
    name,
    request,
    async init() {
      const r = await request('initialize', { protocolVersion: 1, clientCapabilities: {} });
      return r.agentCapabilities;
    },
    async ask(sid, prompt) {
      text.set(sid, '');
      await request('session/prompt', { sessionId: sid, prompt: [{ type: 'text', text: prompt }] });
      return text.get(sid).trim();
    },
    async load(sid) {
      loading = sid;
      await request('session/load', { sessionId: sid, cwd: workdir, mcpServers: [] });
      loading = null;
      text.set(sid, '');
      return replayed.get(sid) ?? 0;
    },
    kill() { proc.kill(); },
  };
}

const step = (label, value) => console.log(`${label.padEnd(44)} ${value}`);
const attempt = async (label, fn) => {
  try { const v = await fn(); step(label, v ?? 'ok'); return v; } catch (e) { step(label, `FAILED ${e.message}`); return undefined; }
};
const CODE_Q = 'What codeword did I give you? Reply with the word only.';

// Scenario 1: fork a running session, move the fork to its own process.
console.log('== 1: fork a running session, move the fork to a new process');
const a = startAgent('A');
const caps = await a.init();
step('capabilities', JSON.stringify({ loadSession: caps.loadSession, sessionCapabilities: caps.sessionCapabilities }));
const main = (await a.request('session/new', { cwd: workdir, mcpServers: [] })).sessionId;
step('A main <- remember PELICAN', await a.ask(main, 'Remember the codeword PELICAN. Reply only: ok'));
const fork = (await a.request('session/fork', { sessionId: main, cwd: workdir, mcpServers: [] })).sessionId;
step('A fork', `${main} -> ${fork}`);
await attempt('A session/close fork', () => a.request('session/close', { sessionId: fork }).then(() => 'ok'));
const b = startAgent('B');
await b.init();
await attempt('B session/load fork (replayed updates)', () => b.load(fork));
await attempt('B fork <- codeword?', () => b.ask(fork, CODE_Q));
await attempt('B fork <- now ZEBRA', () => b.ask(fork, 'The codeword is now ZEBRA. Reply only: ok'));
await attempt('A main <- codeword? (still PELICAN)', () => a.ask(main, CODE_Q));
await attempt('A fork after close <- codeword? (should fail)', () => a.ask(fork, CODE_Q));
a.kill();
await attempt('B fork after A killed <- codeword? (ZEBRA)', () => b.ask(fork, CODE_Q));
b.kill();

// Scenario 2: fork a stopped session: load the source in a temporary process only to fork it.
console.log('== 2: fork a stopped session through a temporary process');
const c = startAgent('C');
await c.init();
await attempt('C session/load main (replayed updates)', () => c.load(main));
const fork2 = await attempt('C fork main', () => c.request('session/fork', { sessionId: main, cwd: workdir, mcpServers: [] }).then((r) => r.sessionId));
c.kill();
if (fork2) {
  const d = startAgent('D');
  await d.init();
  await attempt('D session/load fork2 (replayed updates)', () => d.load(fork2));
  await attempt('D fork2 <- codeword? (PELICAN)', () => d.ask(fork2, CODE_Q));
  d.kill();
}
const e = startAgent('E');
await e.init();
await attempt('E session/load main (unchanged source)', () => e.load(main));
await attempt('E main <- codeword? (PELICAN)', () => e.ask(main, CODE_Q));
e.kill();
process.exit(0);
