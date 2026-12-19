// Attach to an existing AHP session/chat, report how many turns the host knows, send one prompt, print the reply.
// Usage: node prompt.mjs <sdkDir> <sessionUri> <chatUri> <text>
const [sdkDir, session, chat, text] = process.argv.slice(2);
const { ActionType, MessageKind } = await import(`${sdkDir}/dist/types/index.js`);
const { AhpClient } = await import(`${sdkDir}/dist/client/index.js`);
const { WebSocketTransport } = await import(`${sdkDir}/dist/ws/index.js`);

const client = new AhpClient(await WebSocketTransport.connect('ws://127.0.0.1:8765/ahp'), { requestTimeoutMs: 240000 });
client.connect();
await client.initialize({ clientId: `probe-${Date.now()}`, protocolVersions: ['1.1.0'], initialSubscriptions: ['ahp-root://'] });
await client.subscribe(session);
const { result, subscription } = await client.subscribe(chat);
const st = result?.snapshot?.state ?? {};
console.log(`host knows ${st.turns?.length ?? '?'} turns in this chat before prompting`);

let reply = '';
let done = false;
const turnId = crypto.randomUUID();
(async () => {
  for await (const ev of subscription) {
    if (ev.type !== 'action') continue;
    const a = ev.params.action;
    if (ev.params.rejectionReason) console.log(`rejected: ${ev.params.rejectionReason}`);
    if (a.type === 'chat/delta') reply += a.content ?? '';
    if (a.turnId === turnId && ['chat/turnComplete', 'chat/turnCancelled', 'chat/error'].includes(a.type)) {
      if (a.type !== 'chat/turnComplete') console.log(`${a.type}: ${JSON.stringify(a).slice(0, 300)}`);
      done = true;
    }
  }
})();
client.dispatch(chat, { type: ActionType.ChatTurnStarted, turnId, startedAt: new Date().toISOString(), message: { text, origin: { kind: MessageKind.User } } });
const end = Date.now() + 200000;
while (!done && Date.now() < end) await new Promise((r) => setTimeout(r, 200));
console.log(`reply: ${reply.trim()}`);
process.exit(0);
