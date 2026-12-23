// Raw ACP v1 helper for the TUI handover spike.
// Usage:
//   node acp.mjs <workdir> new "<prompt>" -- <cmd> [args...]
//       create a session, run one turn, print the session id and the reply, exit (releases the session)
//   node acp.mjs <workdir> load <sessionId> "<prompt>" -- <cmd> [args...]
//       session/load, describe the replay, run one turn, print the reply, exit
//   node acp.mjs <workdir> hold <sessionId> <seconds> "<prompt before>" "<prompt after>" -- <cmd> [args...]
//       load and keep the process alive; ask before and after waiting (to see what happens while a TUI also has it)
import { spawn } from 'node:child_process';
import readline from 'node:readline';

const argv = process.argv.slice(2);
const sep = argv.indexOf('--');
const [workdir, mode, ...rest] = argv.slice(0, sep);
const [cmd, ...args] = argv.slice(sep + 1);

const proc = spawn(cmd, args, { cwd: workdir, stdio: ['pipe', 'pipe', 'ignore'] });
let nextId = 1;
const pending = new Map();
let text = '';
let loading = false;
const replay = [];

readline.createInterface({ input: proc.stdout }).on('line', (line) => {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  if (msg.id !== undefined && !msg.method) {
    const p = pending.get(msg.id); pending.delete(msg.id);
    return msg.error ? p?.reject(new Error(JSON.stringify(msg.error))) : p?.resolve(msg.result);
  }
  if (msg.method === 'session/update') {
    const u = msg.params.update;
    if (loading) {
      const t = u.content?.type === 'text' ? u.content.text : (u.title ?? '');
      replay.push(`${u.sessionUpdate}${t ? ': ' + String(t).replace(/\s+/g, ' ').slice(0, 60) : ''}`);
      return;
    }
    if (u.sessionUpdate === 'agent_message_chunk' && u.content?.type === 'text') text += u.content.text;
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
const ask = async (sid, prompt) => {
  text = '';
  await request('session/prompt', { sessionId: sid, prompt: [{ type: 'text', text: prompt }] });
  return text.trim();
};
const load = async (sid) => {
  loading = true;
  await request('session/load', { sessionId: sid, cwd: workdir, mcpServers: [] });
  loading = false;
  console.log(`replay: ${replay.length} updates`);
  for (const r of replay) console.log(`  ${r}`);
};

await request('initialize', { protocolVersion: 1, clientCapabilities: {} });
try {
  if (mode === 'new') {
    const sid = (await request('session/new', { cwd: workdir, mcpServers: [] })).sessionId;
    console.log(`session: ${sid}`);
    console.log(`reply: ${await ask(sid, rest[0])}`);
  } else if (mode === 'load') {
    await load(rest[0]);
    console.log(`reply: ${await ask(rest[0], rest[1])}`);
  } else if (mode === 'hold') {
    const [sid, secs, before, after] = rest;
    await load(sid);
    console.log(`before: ${await ask(sid, before)}`);
    console.log(`holding ${secs}s`);
    await new Promise((r) => setTimeout(r, Number(secs) * 1000));
    console.log(`after: ${await ask(sid, after)}`);
  }
} catch (e) {
  console.log(`error: ${e.message}`);
}
proc.kill();
process.exit(0);
