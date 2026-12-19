// Spike host: holds ACP sessions of one agent process and lets several clients attach to them.
// Clients speak a small NDJSON protocol over a Unix socket (see acp.mjs, the `dk acp` stand-in).
// - every session/update is appended to a per-session log and fanned out to all attached clients
// - prompts are queued while a turn runs; the prompter's text is echoed to the other clients as user_message_chunk
// - a permission request goes to every attached client; the first answer wins, the others are told it is resolved
// Usage: node host.mjs <socket> <workdir> <command> [args...]
import { spawn } from 'node:child_process';
import net from 'node:net';
import fs from 'node:fs';
import readline from 'node:readline';

const [socketPath, workdir, cmd, ...args] = process.argv.slice(2);
const log = (...a) => console.error(new Date().toISOString().slice(11, 23), ...a);

// --- agent side (ACP client of the real agent) ---
const agent = spawn(cmd, args, { cwd: workdir, stdio: ['pipe', 'pipe', 'ignore'] });
let nextId = 1;
const pending = new Map();
const sendAgent = (m) => agent.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\n');
const request = (method, params) => {
  const id = nextId++;
  sendAgent({ id, method, params });
  return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
};

const sessions = new Map(); // sessionId -> { log: [], clients: Set, queue: [], running: false, title }
let permSeq = 1;
const perms = new Map(); // permId -> { agentReqId, sessionId, params, resolved }

function fanout(sessionId, event, except) {
  const s = sessions.get(sessionId);
  if (!s) return;
  for (const c of s.clients) if (c !== except) c.send(event);
}

function record(sessionId, update, except) {
  const s = sessions.get(sessionId);
  s.log.push(update);
  fanout(sessionId, { ev: 'update', sessionId, update }, except);
}

readline.createInterface({ input: agent.stdout }).on('line', (line) => {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  if (msg.id !== undefined && !msg.method) {
    const p = pending.get(msg.id); pending.delete(msg.id);
    return msg.error ? p?.reject(new Error(JSON.stringify(msg.error))) : p?.resolve(msg.result);
  }
  if (msg.method === 'session/update') {
    const sid = msg.params.sessionId;
    if (sessions.has(sid)) record(sid, msg.params.update);
    return;
  }
  if (msg.method === 'session/request_permission') {
    const permId = permSeq++;
    const sid = msg.params.sessionId;
    perms.set(permId, { agentReqId: msg.id, sessionId: sid, params: msg.params, resolved: false });
    log(`permission ${permId} asked in ${sid} -> ${sessions.get(sid)?.clients.size ?? 0} clients`);
    fanout(sid, { ev: 'permission', permId, sessionId: sid, params: msg.params });
    return;
  }
  if (msg.id !== undefined && msg.method) {
    sendAgent({ id: msg.id, error: { code: -32601, message: 'not supported' } });
  }
});

const init = await request('initialize', { protocolVersion: 1, clientCapabilities: {} });
log('agent capabilities', JSON.stringify(init.agentCapabilities?.sessionCapabilities));

async function runQueue(sessionId) {
  const s = sessions.get(sessionId);
  if (s.running) return;
  const next = s.queue.shift();
  if (!next) return;
  s.running = true;
  const text = next.prompt.map((b) => b.text ?? '').join('');
  log(`turn starts in ${sessionId} from ${next.client.name}: ${JSON.stringify(text).slice(0, 60)}`);
  // Echo the prompt to every other attached client, and keep it in the log for replay.
  record(sessionId, { sessionUpdate: 'user_message_chunk', content: { type: 'text', text } }, next.client);
  let result;
  try {
    result = await request('session/prompt', { sessionId, prompt: next.prompt });
  } catch (e) {
    result = { error: e.message };
  }
  log(`turn ends in ${sessionId}: ${JSON.stringify(result)}`);
  next.client.send({ ev: 'prompt_done', reqId: next.reqId, result });
  s.running = false;
  runQueue(sessionId);
}

// --- client side ---
try { fs.unlinkSync(socketPath); } catch {}
let clientSeq = 1;
net.createServer((sock) => {
  const client = {
    name: `client${clientSeq++}`,
    send: (m) => sock.write(JSON.stringify(m) + '\n'),
    attached: new Set(),
  };
  log(`${client.name} connected`);
  sock.on('close', () => {
    for (const sid of client.attached) sessions.get(sid)?.clients.delete(client);
    log(`${client.name} closed`);
  });
  sock.on('error', () => {});
  readline.createInterface({ input: sock }).on('line', async (line) => {
    const m = JSON.parse(line);
    const reply = (body) => client.send({ ev: 'reply', reqId: m.reqId, ...body });
    try {
      switch (m.op) {
        case 'hello':
          client.name = m.name ?? client.name;
          return reply({});
        case 'new': {
          const r = await request('session/new', { cwd: m.cwd ?? workdir, mcpServers: [] });
          sessions.set(r.sessionId, { log: [], clients: new Set(), queue: [], running: false, created: new Date().toISOString() });
          log(`${client.name} created ${r.sessionId}`);
          return reply({ sessionId: r.sessionId, modes: r.modes });
        }
        case 'list':
          return reply({ sessions: [...sessions.entries()].map(([id, s]) => ({ sessionId: id, cwd: workdir, updatedAt: s.created, title: `host session (${s.log.length} updates)` })) });
        case 'attach': {
          const s = sessions.get(m.sessionId);
          if (!s) return reply({ error: `no session ${m.sessionId}` });
          s.clients.add(client);
          client.attached.add(m.sessionId);
          log(`${client.name} attached to ${m.sessionId} (replay ${s.log.length})`);
          // Replay the log, then any open permission requests, then reply.
          for (const update of s.log) client.send({ ev: 'update', sessionId: m.sessionId, update, replay: true });
          for (const [permId, p] of perms) if (p.sessionId === m.sessionId && !p.resolved) client.send({ ev: 'permission', permId, sessionId: m.sessionId, params: p.params });
          return reply({ replayed: s.log.length, running: s.running });
        }
        case 'prompt': {
          const s = sessions.get(m.sessionId);
          s.queue.push({ client, reqId: m.reqId, prompt: m.prompt });
          if (s.running) log(`${client.name} prompt queued in ${m.sessionId} (queue ${s.queue.length})`);
          return runQueue(m.sessionId);
        }
        case 'cancel':
          sendAgent({ method: 'session/cancel', params: { sessionId: m.sessionId } });
          return reply({});
        case 'answer': {
          const p = perms.get(m.permId);
          if (!p || p.resolved) {
            log(`${client.name} answered permission ${m.permId} too late; ignored`);
            return reply({ error: 'already resolved' });
          }
          p.resolved = true;
          sendAgent({ id: p.agentReqId, result: m.result });
          log(`${client.name} answered permission ${m.permId}: ${JSON.stringify(m.result)}`);
          fanout(p.sessionId, { ev: 'permission_resolved', permId: m.permId, by: client.name, result: m.result }, client);
          return reply({});
        }
      }
    } catch (e) {
      reply({ error: e.message });
    }
  });
}).listen(socketPath, () => log(`listening on ${socketPath}`));
