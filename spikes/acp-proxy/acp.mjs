// Spike `dk acp`: an ACP agent on stdio that relays to host.mjs over its Unix socket.
// An ACP client (Toad, an editor) starts it as its agent command.
// Usage: node acp.mjs [--attach <sessionId|latest>]     (socket from SPIKE_SOCKET)
// --attach is the fallback for clients that cannot list or load sessions: session/new attaches instead of creating.
import net from 'node:net';
import readline from 'node:readline';
import fs from 'node:fs';

const socketPath = process.env.SPIKE_SOCKET;
const attachArg = process.argv.includes('--attach') ? process.argv[process.argv.indexOf('--attach') + 1] : null;
const trace = process.env.SPIKE_TRACE ? fs.createWriteStream(process.env.SPIKE_TRACE, { flags: 'a' }) : null;
const t = (dir, m) => trace?.write(`${new Date().toISOString().slice(11, 23)} ${dir} ${JSON.stringify(m)}\n`);

// --- host connection ---
const sock = net.createConnection(socketPath);
let hostSeq = 1;
const hostPending = new Map();
const hostCall = (op, body = {}) => {
  const reqId = hostSeq++;
  sock.write(JSON.stringify({ op, reqId, ...body }) + '\n');
  return new Promise((resolve) => hostPending.set(reqId, resolve));
};

// --- ACP towards the client on stdio ---
const out = (m) => { t('->', m); process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\n'); };
let clientSeq = 1;
const clientPending = new Map();
const permByClientReq = new Map();
const clientRequest = (method, params) => {
  const id = `dk-${clientSeq++}`;
  out({ id, method, params });
  return new Promise((resolve) => clientPending.set(id, resolve));
};

readline.createInterface({ input: sock }).on('line', async (line) => {
  const m = JSON.parse(line);
  if (m.ev === 'reply' || m.ev === 'prompt_done') {
    const r = hostPending.get(m.reqId); hostPending.delete(m.reqId);
    return r?.(m);
  }
  if (m.ev === 'update') return out({ method: 'session/update', params: { sessionId: m.sessionId, update: m.update } });
  if (m.ev === 'permission') {
    const answer = await clientRequest('session/request_permission', m.params);
    t('perm', { permId: m.permId, answer });
    await hostCall('answer', { permId: m.permId, result: answer.result ?? { outcome: { outcome: 'cancelled' } } });
    return;
  }
  if (m.ev === 'permission_resolved') {
    // ACP has no way to withdraw a request the client is showing; we can only note it.
    t('perm-resolved-elsewhere', m);
    return;
  }
});

await hostCall('hello', { name: process.env.SPIKE_NAME ?? 'dk-acp' });

async function attach(sessionId) {
  const r = await hostCall('attach', { sessionId });
  return r;
}

readline.createInterface({ input: process.stdin }).on('line', async (line) => {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  t('<-', msg);
  if (msg.id !== undefined && !msg.method) {
    const r = clientPending.get(msg.id); clientPending.delete(msg.id);
    return r?.(msg);
  }
  const respond = (result) => out({ id: msg.id, result });
  const fail = (message) => out({ id: msg.id, error: { code: -32603, message } });
  switch (msg.method) {
    case 'initialize':
      return respond({
        protocolVersion: 1,
        agentCapabilities: { loadSession: true, sessionCapabilities: { list: {} }, promptCapabilities: {} },
        agentInfo: { name: 'dk-acp-spike', version: '0' },
        authMethods: [],
      });
    case 'session/new': {
      if (attachArg) {
        let sid = attachArg;
        if (sid === 'latest') {
          const l = await hostCall('list');
          sid = l.sessions.at(-1)?.sessionId;
        }
        const r = await attach(sid);
        if (r.error) return fail(r.error);
        return respond({ sessionId: sid });
      }
      const r = await hostCall('new', { cwd: msg.params.cwd });
      if (r.error) return fail(r.error);
      await attach(r.sessionId);
      return respond({ sessionId: r.sessionId, modes: r.modes });
    }
    case 'session/list': {
      const r = await hostCall('list');
      return respond({ sessions: r.sessions });
    }
    case 'session/load': {
      const r = await attach(msg.params.sessionId);
      if (r.error) return fail(r.error);
      return respond({});
    }
    case 'session/prompt': {
      const r = await hostCall('prompt', { sessionId: msg.params.sessionId, prompt: msg.params.prompt });
      if (r.result?.error) return fail(r.result.error);
      return respond(r.result);
    }
    case 'session/cancel':
      await hostCall('cancel', { sessionId: msg.params.sessionId });
      return;
    case 'session/set_mode':
      return respond({});
    default:
      if (msg.id !== undefined) out({ id: msg.id, error: { code: -32601, message: `not supported: ${msg.method}` } });
  }
});
sock.on('close', () => process.exit(0));
