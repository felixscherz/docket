// Appends opencode 2 events to a file, with DOCKET_SESSION, for the docket TUI spike.
import { appendFileSync } from 'node:fs';
const LOG = '$SCRATCH/tui-logs/oc-plugin.jsonl';
const log = (o) => appendFileSync(LOG, JSON.stringify(o) + '\n');
export default {
  id: 'docket-events',
  setup: async (ctx) => {
    log({ setup: true, keys: Object.keys(ctx ?? {}), docket_session: process.env.DOCKET_SESSION ?? null, pid: process.pid });
    if (typeof ctx?.event?.subscribe !== 'function') return;
    const controller = new AbortController();
    (async () => {
      for await (const input of ctx.event.subscribe({ signal: controller.signal })) {
        const d = input.data ?? {};
        if (/delta|part\.updated/.test(input.type)) continue;
        log({ type: input.type, sid: d.sessionID ?? d.info?.sessionID ?? d.id ?? null, docket_session: process.env.DOCKET_SESSION ?? null });
      }
    })().catch((e) => log({ error: String(e) }));
    return async () => controller.abort();
  },
};
