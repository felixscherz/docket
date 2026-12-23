// Made-up snapshots in the shape of `dk watch`, which change every few seconds: to look at a full office without
// starting a single agent.
let n = 0x3a1f;
const id = () => { n = (n * 7919 + 104729) % 0xffffffff; return n.toString(16).padStart(8, '0') + 'c0de'; };
const pick = (a) => a[Math.floor(Math.random() * a.length)];
const HARNESS = [['claude', 'Opus'], ['opencode', 'GPT'], ['codex', 'Codex']];

function session(by, activity = 'idle', over = {}) {
  const i = id();
  const [harness, model] = pick(HARNESS);
  return withRequest({ id: i, handle: i.slice(0, 4), harness, started_by: by, state: 'active', activity,
    main: false, model: { id: model, name: model }, launcher: [harness], request: null, ...over });
}
function withRequest(s) {
  s.request = s.activity === 'waiting'
    ? { rid: 1, method: 'session/request_permission', params: { toolCall: { title: pick(['git push origin HEAD', 'npm install left-pad', 'rm -rf build/']) } } }
    : null;
  return s;
}
const icon = (text, color) => ({ text, color, image: null, problem: null });
const ws = (slug, sessions, over = {}) => ({ slug, title: slug, state: 'active', created_by: 'me', repos: {}, sessions, ...over });
const prs = (...states) => ({ repos: { api: { branch: 'x', prs: states.map((state, i) => ({ number: 40 + i, state, title: 'A PR' })) } } });

export function demo(emit) {
  const po = 'bot:po';
  const ops = 'bot:ops';
  const snap = {
    bots: [
      { name: 'po', path: '/bots/po', status: 'ok', icon: icon('P', '#8560ac'), sessions: [session('me', 'working', { main: true }), session('me'), session('schedule', 'working')] },
      { name: 'ops', path: '/bots/ops', status: 'ok', icon: icon('O', '#c2622d'), sessions: [session('me', 'idle', { main: true })] },
      { name: 'scribe', path: '/bots/scribe', status: 'ok', icon: icon('S', '#2f7fa8'), sessions: [] },
    ],
    projects: [
      { path: '/p/acme', name: 'acme', available: true, icon: icon('A', '#3b8040'), sessions: [session('me')], workspaces: [
        ws('acme-7042', [session(po, 'working'), session(po, 'working'), session('me', 'waiting')], { created_by: po, prs: prs('OPEN') }),
        ws('acme-7051', [session(po, 'waiting'), session(po)], { created_by: po, prs: prs('MERGED', 'OPEN') }),
        ws('fix-login', [session('me', 'working')]),
        ws('bump-deps', [], { state: 'setting_up' }),
      ] },
      { path: '/p/docket', name: 'docket', available: true, icon: icon('D', '#b8423f'), sessions: [], workspaces: [
        ws('office-view', [session('me', 'working'), session('me', 'idle', { state: 'interrupted' })]),
        ws('triggers', [1, 2, 3, 4, 5].map(() => session(ops, 'working')), { created_by: ops }),
      ] },
      { path: '/p/website', name: 'website', available: true, icon: icon('W', '#777b0d'), sessions: [], workspaces: [
        ws('new-landing-page', [session('me', 'idle', { state: 'error' }), session(ops)], { state: 'setup_failed' }),
      ] },
      { path: '/p/notes', name: 'notes', available: true, icon: icon('N', '#5a6b8c'), sessions: [], workspaces: [] },
      { path: '/p/old-shop', name: 'old-shop', available: false, icon: icon('O', '#7a5a48'), sessions: [], workspaces: [] },
    ],
  };
  const push = () => emit(JSON.stringify({ type: 'snapshot', snapshot: snap }));
  push();
  setInterval(() => {
    const open = snap.projects.flatMap((p) => p.workspaces).filter((w) => w.state === 'active');
    const w = pick(open);
    const r = Math.random();
    if (r < 0.3 && w.sessions.length < 6) w.sessions.push(session(pick(['me', po, ops]), 'working'));
    else if (r < 0.45 && w.sessions.length > 1) w.sessions.splice(Math.floor(Math.random() * w.sessions.length), 1);
    else {
      const s = pick([...w.sessions, ...snap.bots.flatMap((b) => b.sessions)]);
      if (s.state === 'active') { s.activity = pick(['working', 'working', 'idle', 'waiting']); withRequest(s); }
    }
    push();
  }, 3500);
  return (i) => `This is ${i.slice(0, 4)}. I moved the parser into its own module, and all 42 tests pass.\n\nNext I would open the PR.`;
}
