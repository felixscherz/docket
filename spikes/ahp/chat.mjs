const [sdkDir, session] = process.argv.slice(2);
const { AhpClient } = await import(`${sdkDir}/dist/client/index.js`);
const { WebSocketTransport } = await import(`${sdkDir}/dist/ws/index.js`);
const c = new AhpClient(await WebSocketTransport.connect('ws://127.0.0.1:8765/ahp'), { requestTimeoutMs: 60000 });
c.connect();
const init = await c.initialize({ clientId: 'chat-probe', protocolVersions: ['1.1.0'], initialSubscriptions: ['ahp-root://'] });
const root = init.snapshots.find((s) => s.resource === 'ahp-root://').state;
console.log('root keys:', Object.keys(root).join(', '));
console.log('agent capabilities:', JSON.stringify(root.agents?.map((a) => ({ p: a.provider, caps: a.capabilities }))).slice(0, 400));
for (const [m, p] of [['createChat', { channel: `ahp-chat:/${crypto.randomUUID()}`, session }], ['listSessions', {}]]) {
  try { const r = await c.request(m, p); console.log(m, 'ok', JSON.stringify(r).slice(0, 200)); }
  catch (e) { console.log(m, 'failed:', e.message); }
}
process.exit(0);
