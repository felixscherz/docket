// Second, scripted ACP client: starts acp.mjs, loads an existing host session and drives it,
// to test what another client (Toad) sees of turns it did not start.
// Usage: node client2.mjs <sessionId|latest> <action> [text]
//   action: prompt <text>      send a prompt and wait for the turn
//           allow | deny       wait for a permission request and answer it
//           list               print session/list
import { spawn } from 'node:child_process';
import readline from 'node:readline';
import path from 'node:path';

const [target, action, text] = process.argv.slice(2);
const here = path.dirname(new URL(import.meta.url).pathname);
const proc = spawn('node', [path.join(here, 'acp.mjs')], { stdio: ['pipe', 'pipe', 'inherit'], env: { ...process.env, SPIKE_NAME: 'client2' } });
let nextId = 1;
const pending = new Map();
let permWaiter = null;
let said = '';
const send = (m) => proc.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\n');
const request = (method, params) => {
  const id = nextId++;
  send({ id, method, params });
  return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
};
readline.createInterface({ input: proc.stdout }).on('line', (line) => {
  const msg = JSON.parse(line);
  if (msg.id !== undefined && !msg.method) {
    const p = pending.get(msg.id); pending.delete(msg.id);
    return msg.error ? p?.reject(new Error(JSON.stringify(msg.error))) : p?.resolve(msg.result);
  }
  if (msg.method === 'session/update') {
    const u = msg.params.update;
    if (u.sessionUpdate === 'agent_message_chunk') said += u.content?.text ?? '';
    return;
  }
  if (msg.method === 'session/request_permission') {
    console.log('client2 got permission request:', msg.params.toolCall?.title);
    if (permWaiter) permWaiter(msg); else send({ id: msg.id, result: { outcome: { outcome: 'cancelled' } } });
  }
});

await request('initialize', { protocolVersion: 1, clientCapabilities: {} });
const list = await request('session/list', {});
if (action === 'list') { console.log(JSON.stringify(list, null, 1)); proc.kill(); process.exit(0); }
const sid = target === 'latest' ? list.sessions.at(-1).sessionId : target;
await request('session/load', { sessionId: sid, cwd: process.cwd(), mcpServers: [] });
console.log(`client2 attached to ${sid}, replay text length ${said.length}`);
said = '';

if (action === 'prompt') {
  const r = await request('session/prompt', { sessionId: sid, prompt: [{ type: 'text', text }] });
  console.log('client2 turn done:', JSON.stringify(r), '| agent said:', said.trim().slice(0, 200));
} else if (action === 'allow' || action === 'deny') {
  const msg = await new Promise((resolve) => { permWaiter = resolve; });
  const opt = msg.params.options.find((o) => o.kind?.startsWith(action === 'allow' ? 'allow' : 'reject')) ?? msg.params.options[0];
  send({ id: msg.id, result: { outcome: { outcome: 'selected', optionId: opt.optionId } } });
  console.log('client2 answered', opt.optionId);
  await new Promise((r) => setTimeout(r, 1500));
}
proc.kill();
process.exit(0);
