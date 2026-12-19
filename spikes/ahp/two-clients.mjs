// Spike script, see docs/spike-ahp.md. Run against ahp-acp-gateway with spikes/ahp/gateway.json ($SCRATCH = a scratch folder).
// Spike: two AHP clients on one session hosted by ahp-acp-gateway.
// Usage: node two-clients.mjs <sdkDir> <provider> <workdir>
const [sdkDir, provider, workdir] = process.argv.slice(2);
const { ActionType, MessageKind } = await import(`${sdkDir}/dist/types/index.js`);
const { AhpClient } = await import(`${sdkDir}/dist/client/index.js`);
const { WebSocketTransport } = await import(`${sdkDir}/dist/ws/index.js`);

const URL = 'ws://127.0.0.1:8765/ahp';
const t0 = Date.now();
const log = (who, msg) => console.log(`${String(Date.now() - t0).padStart(6)}ms ${who.padEnd(2)} ${msg}`);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function short(env) {
  const a = env.action ?? {};
  const bits = [a.type];
  if (a.toolName) bits.push(`tool=${a.toolName}`);
  if (a.toolCallId) bits.push(`id=${String(a.toolCallId).slice(0, 8)}`);
  if (a.type === 'chat/toolCallReady') bits.push(`confirmed=${a.confirmed ?? 'PENDING'}`);
  if (a.approved !== undefined) bits.push(`approved=${a.approved}`);
  if (a.message?.text) bits.push(`text="${a.message.text.slice(0, 40)}"`);
  if (env.rejectionReason) bits.push(`REJECTED: ${env.rejectionReason}`);
  if (env.origin?.clientId) bits.push(`from=${env.origin.clientId}`);
  return `seq=${env.serverSeq} ${bits.join(' ')}`;
}

async function makeClient(name, opts = {}) {
  const transport = await WebSocketTransport.connect(URL);
  const client = new AhpClient(transport, { requestTimeoutMs: 240000 });
  const state = { name, client, lastSeq: 0, seen: [], pending: new Map(), text: '' };
  client.connect();
  const res = opts.reconnect
    ? await client.reconnect({ clientId: name, lastSeenServerSeq: opts.reconnect.lastSeq, subscriptions: opts.reconnect.subs })
    : await client.initialize({ clientId: name, protocolVersions: ['1.1.0', '1.0.0', '0.3.0'], initialSubscriptions: ['ahp-root://'] });
  state.init = res;
  return state;
}

function pump(state, sub) {
  (async () => {
    for await (const ev of sub) {
      if (ev.type !== 'action') continue;
      const env = ev.params;
      state.lastSeq = Math.max(state.lastSeq, env.serverSeq ?? 0);
      state.seen.push(env);
      const a = env.action;
      if (a.type === 'chat/delta') { state.text += a.content ?? ''; continue; }
      if (a.type === 'chat/reasoning') continue;
      if (a.type === 'chat/toolCallReady' && !a.confirmed) state.pending.set(a.toolCallId, { turnId: a.turnId, chat: env.channel, a });
      if (a.type === 'chat/toolCallConfirmed' || a.type === 'chat/toolCallComplete') state.pending.delete(a.toolCallId);
      log(state.name, short(env));
    }
  })();
  return sub;
}

async function subscribe(state, uri) {
  try {
    const { result, subscription } = await state.client.subscribe(uri);
    pump(state, subscription);
    return result;
  } catch (e) { log(state.name, `subscribe ${uri} failed: ${e.message}`); return {}; }
}

function startTurn(state, chat, text) {
  const turnId = crypto.randomUUID();
  state.client.dispatch(chat, {
    type: ActionType.ChatTurnStarted, turnId, startedAt: new Date().toISOString(),
    message: { text, origin: { kind: MessageKind.User } },
  });
  return turnId;
}

async function waitFor(pred, ms, what) {
  const end = Date.now() + ms;
  while (Date.now() < end) { if (pred()) return true; await sleep(200); }
  log('--', `timeout waiting for ${what}`);
  return false;
}
const turnDone = (st, turnId) => st.seen.some((e) => e.action?.turnId === turnId && ['chat/turnComplete', 'chat/turnCancelled', 'chat/error'].includes(e.action.type));

// 1. Two clients connect.
const A = await makeClient('A');
const B = await makeClient('B');
log('--', `A initialized: protocol=${A.init.protocolVersion} snapshots=${A.init.snapshots?.length}`);
const agents = A.init.snapshots?.find((s) => s.resource === 'ahp-root://')?.state?.agents?.map((x) => x.provider ?? x.id);
log('--', `agents: ${JSON.stringify(agents)}`);

// 2. A creates a session; both follow it.
const session = `ahp-session:/${crypto.randomUUID()}`;
log('--', `A createSession ${provider}`);
const created = await A.client.request('createSession', { channel: session, provider, workingDirectories: [`file://${workdir}`] })
  .catch((e) => ({ error: e.message }));
log('--', `createSession -> ${JSON.stringify(created).slice(0, 200)}`);
const sA = await subscribe(A, session);
await subscribe(B, session);
const sessionState = sA?.snapshot?.state ?? sA?.state;
const chat = sessionState?.defaultChat ?? sessionState?.chats?.[0]?.resource;
log('--', `chat=${chat}`);
await subscribe(A, chat);
await subscribe(B, chat);

// 3. A prompts something that needs a permission; B answers it.
const turn1 = startTurn(A, chat, 'Run the shell command `echo spike-ok > proof.txt` in the working directory using your bash/shell tool, then reply with one word: done.');
log('A', `started turn1 ${turn1.slice(0, 8)}`);
await sleep(1500);
// 3b. A second prompt while the turn runs (from B).
startTurn(B, chat, 'Also say hello.');
log('B', 'tried to start a second turn while turn1 runs');

const gotPerm = await waitFor(() => B.pending.size > 0 || turnDone(B, turn1), 120000, 'permission or turn end');
if (B.pending.size > 0) {
  const [toolCallId, p] = [...B.pending.entries()][0];
  log('B', `sees pending tool call ${toolCallId.slice(0, 8)}; A sees it too: ${A.pending.has(toolCallId)}`);
  const opt = p.a.options?.find?.((o) => /allow|approve/i.test(o.kind ?? o.id ?? '')) ?? undefined;
  B.client.dispatch(chat, { type: ActionType.ChatToolCallConfirmed, turnId: p.turnId, toolCallId, approved: true, confirmed: 'user-action', ...(opt ? { selectedOptionId: opt.id } : {}) });
  log('B', 'confirmed it');
  await sleep(300);
  A.client.dispatch(chat, { type: ActionType.ChatToolCallConfirmed, turnId: p.turnId, toolCallId, approved: false, reason: 'denied' });
  log('A', 'tried to deny the same tool call after B approved');
} else log('--', `no permission request arrived (gotPerm=${gotPerm})`);

await waitFor(() => turnDone(A, turn1), 180000, 'turn1 end');
log('--', `turn1 text seen by A: "${A.text.trim().slice(0, 120)}"`);
log('--', `turn1 text seen by B: "${B.text.trim().slice(0, 120)}"`);

// 4. B disconnects; A runs a turn; B reconnects and replays.
const bLast = B.lastSeq;
await B.client.shutdown();
log('B', `disconnected at seq=${bLast}`);
A.text = '';
const turn2 = startTurn(A, chat, 'Reply with exactly: second-turn');
await waitFor(() => turnDone(A, turn2), 180000, 'turn2 end');
log('A', `turn2 done: "${A.text.trim().slice(0, 60)}"`);

const B2 = await makeClient('B', { reconnect: { lastSeq: bLast, subs: ['ahp-root://', session, chat] } });
const replay = B2.init;
const kind = replay.type ?? (replay.actions ? 'replay' : replay.snapshots ? 'snapshots' : Object.keys(replay));
const n = replay.actions?.length ?? replay.snapshots?.length;
log('B', `reconnected: ${JSON.stringify(kind)} items=${n}`);
const replayedTurn2 = (replay.actions ?? []).some((e) => e.action?.turnId === turn2);
log('B', `replay contains turn2: ${replayedTurn2}`);

console.log(JSON.stringify({ session, chat, A_seen: A.seen.length, B_seen_before_disconnect: B.seen.length, replayItems: n, replayedTurn2 }));
process.exit(0);
