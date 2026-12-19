// Spike: does ACP session/fork give a new session the main session's context, and do the two stay independent?
// Speaks raw ACP v1 (NDJSON JSON-RPC over stdio) to an agent process.
// Usage: node fork.mjs <workdir> <command> [args...]   e.g. node fork.mjs /tmp/ws opencode acp
import { spawn } from 'node:child_process';
import readline from 'node:readline';

const [workdir, cmd, ...args] = process.argv.slice(2);
const agent = spawn(cmd, args, { cwd: workdir, stdio: ['pipe', 'pipe', 'ignore'] });
let nextId = 1;
const pending = new Map();
const text = new Map(); // sessionId -> reply text of the current turn

readline.createInterface({ input: agent.stdout }).on('line', (line) => {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  if (msg.id !== undefined && !msg.method) {
    const p = pending.get(msg.id); pending.delete(msg.id);
    return msg.error ? p?.reject(new Error(JSON.stringify(msg.error))) : p?.resolve(msg.result);
  }
  if (msg.method === 'session/update') {
    const u = msg.params.update;
    if (u.sessionUpdate === 'agent_message_chunk' && u.content?.type === 'text') {
      text.set(msg.params.sessionId, (text.get(msg.params.sessionId) ?? '') + u.content.text);
    }
    return;
  }
  if (msg.method === 'session/request_permission') {
    const opt = msg.params.options.find((o) => o.kind?.startsWith('allow')) ?? msg.params.options[0];
    agent.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { outcome: { outcome: 'selected', optionId: opt.optionId } } }) + '\n');
    return;
  }
  if (msg.id !== undefined && msg.method) {
    agent.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: msg.id, error: { code: -32601, message: 'not supported' } }) + '\n');
  }
});

function request(method, params) {
  const id = nextId++;
  agent.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
}
async function ask(sessionId, prompt) {
  text.set(sessionId, '');
  await request('session/prompt', { sessionId, prompt: [{ type: 'text', text: prompt }] });
  return text.get(sessionId).trim();
}

const init = await request('initialize', { protocolVersion: 1, clientCapabilities: {} });
console.log('session capabilities:', JSON.stringify(init.agentCapabilities?.sessionCapabilities ?? init.agentCapabilities));
const main = (await request('session/new', { cwd: workdir, mcpServers: [] })).sessionId;
console.log('main   <-', await ask(main, 'Remember the codeword PELICAN. Reply only: ok'));

let fork;
try {
  fork = (await request('session/fork', { sessionId: main, cwd: workdir, mcpServers: [] })).sessionId;
} catch (e) {
  console.log('session/fork failed:', e.message);
  agent.kill(); process.exit(0);
}
console.log(`forked ${main} -> ${fork}`);
console.log('fork   <-', await ask(fork, 'What codeword did I give you? Reply with the word only.'));
console.log('fork   <-', await ask(fork, 'The codeword is now ZEBRA. Reply only: ok'));
console.log('main   <-', await ask(main, 'What codeword did I give you? Reply with the word only.'));
console.log('fork   <-', await ask(fork, 'What codeword did I give you? Reply with the word only.'));
agent.kill();
process.exit(0);
