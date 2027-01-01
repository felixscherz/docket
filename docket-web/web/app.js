// docket's GUI (docs/specs/gui.md). Everything goes through dk-web's bridge to dk serve:
// POST /api/op for one request, a WebSocket on /api/stream for `watch` and `attach`.

import { html, render, createContext, useContext, useState, useEffect, useLayoutEffect, useRef, useMemo } from '/vendor/preact-htm.js';
import { marked } from '/vendor/marked.js';
import DOMPurify from '/vendor/purify.js';
import { createOffice } from '/office.js';

const NOT_RUNNING = 'dk serve is not running; start it with dk serve';
const LOGIN = 'Not logged in: open the URL dk-web printed when it started.';
const RETRY_MS = 2000;

// ---------- the app ----------

// In docket's Mac app (docs/specs/app.md) the page is opened with `#app=<key>`: the key goes into the links the
// app catches, and the app ignores those without it, so the same link in an agent's text does nothing. It is kept
// for reloads of this tab, and taken out of the address.
const APP_KEY = (() => {
  const m = location.hash.match(/^#app=([0-9a-f]+)$/);
  if (m) {
    sessionStorage.setItem('dk-app', m[1]);
    history.replaceState(null, '', location.pathname + location.search);
  }
  return sessionStorage.getItem('dk-app');
})();
const appLink = (what) => `docket-app://${what}?k=${APP_KEY}`;
// The app calls the page, never the other way round. `notice(text)` shows a line in the banner; `open(session)` is a
// click on a notification, for "Needs you" when `session` is null; `state(allowed)` says what the app's notifications
// go by, and takes whether macOS allows them (null when that is not known). `commands` has a function per shortcut,
// which the app's menu calls (`SHORTCUTS` in docket-app/src/lib.rs); `App` fills it in.
let showAppNotice = () => {};
let showAppClick = () => {};
let appState = () => null;
const queued = [];
const clicked = [];
window.docketApp = {
  notice: (text) => { queued.push(String(text)); showAppNotice(); },
  open: (session) => { clicked.push(session); showAppClick(); },
  state: (allowed) => appState(allowed),
  commands: {},
};
// What tells an event from others, made the same way by the app (`event_key` in docket-app/src/notify.rs).
const eventKey = (ev) => [ev.event, ev.time, ev.session?.id, ev.data?.from, ev.data?.text].map((x) => x || '').join('|');

// ---------- dialogs ----------

// The page's own, since the Mac app's web view has none of the browser's: there `confirm` answers "Cancel" and
// `alert` shows nothing (docs/specs/app.md). Resolves to whether I chose `yes`; Escape does not. The focus starts on
// "Cancel", so a stray Enter confirms nothing.
function dialog(text, yes, cancel) {
  return new Promise((resolve) => {
    const button = (label, value, testid) => {
      const b = document.createElement('button');
      b.textContent = label;
      b.dataset.testid = testid;
      b.onclick = () => d.close(value);
      return b;
    };
    const d = document.createElement('dialog');
    d.className = 'ask';
    d.dataset.testid = 'dialog';
    const p = document.createElement('p');
    p.textContent = text;
    const row = document.createElement('div');
    if (cancel) row.append(button(cancel, '', 'dialog-cancel'));
    row.append(button(yes, 'yes', 'dialog-yes'));
    d.append(p, row);
    // Escape closes the dialog and nothing behind it.
    d.addEventListener('keydown', (e) => e.stopPropagation());
    d.addEventListener('close', () => { d.remove(); resolve(d.returnValue === 'yes'); });
    document.body.append(d);
    d.showModal();
    row.firstChild.focus();
  });
}
const ask = (text, yes) => dialog(text, yes, 'Cancel');
const tell = (text) => dialog(text, 'OK');

const READ_ONLY = {
  handed_over: 'This session was handed to its TUI; it is finished there.',
  ended: 'This session has ended.',
  error: 'This session failed; start a new one or fork it.',
};

// ---------- machines (docs/specs/machines.md, "The page") ----------

// What is on another machine has its machine in front of its ID or path, wherever the page keeps one: `server|<id>`,
// `project:server|/path`, `ws:server|/path/<slug>`, `term:server|<id>`. A bot's address has it after the name, as in `dk`:
// `bot:po@server`. What is on this machine is written without one, so tabs saved before stay good. `op` and `stream`
// take it off again and send the request there.
let OWN = ''; // this machine's name
const PLACE = /^((?:project|ws|term|group):)?([a-z0-9][a-z0-9._-]*)\|/;
const machineOf = (key) => PLACE.exec(key || '')?.[2] || null;
const plain = (key) => (key || '').replace(PLACE, '$1');
const onMachine = (x, m) => (m && x ? `${m}|${x}` : x);
// An address as machine `m` writes it, as this page does: a person, a bot or a session's ID.
function here(address, m) {
  if (!address) return address;
  const i = address.lastIndexOf('@');
  const [name, at] = i > 0 ? [address.slice(0, i), address.slice(i + 1)] : [address, m];
  if (!at || at === OWN) return name;
  return /^(bot|user|group):/.test(name) ? `${name}@${at}` : onMachine(name, at);
}
const botAt = (b) => (b.machine ? `${b.name}@${b.machine}` : b.name);

function addressed(req) {
  const out = { ...req };
  let on = req.on || null;
  const take = (k, re) => {
    const m = typeof out[k] === 'string' && re.exec(out[k]);
    if (!m) return;
    on = m[2];
    out[k] = re === PLACE ? plain(out[k]) : m[1];
  };
  for (const k of ['id', 'project', 'space', 'fork']) take(k, PLACE);
  if (req.op === 'bot_add') take('path', PLACE);
  take('space', /^(bot:.+)@([^@]+)$/);
  if (req.op === 'bot_start' || req.op === 'bot_clear') take('name', /^(.+)@([^@]+)$/);
  delete out.on;
  if (on) out.on = on;
  return out;
}
// The IDs and paths of what a request made, with their machine.
const MAKES = { session_new: null, bot_start: null, bot_clear: null, term_new: 'id', project_new: 'path', project_add: 'path' };
function made({ op: name, on }, r) {
  if (!r.ok || !on || !(name in MAKES)) return r;
  const k = MAKES[name];
  return { ...r, data: k ? { ...r.data, [k]: onMachine(r.data[k], on) } : onMachine(r.data, on) };
}

// A machine's snapshot with the machine in it: `m` is null for this one, and `away` says that it is an old one.
function placed(snap, m, away) {
  if (!snap) return null;
  // On a shared docket, `other` is the name of the person something is for when that is not me, and `mine` says that it
  // is for me or for everyone (docs/specs/identities.md).
  const people = snap.people || [];
  const shared = people.length > 1;
  const known = (name) => people.find((p) => p.name === name);
  const whose = (x) => {
    const other = shared && x.for && x.for !== snap.you;
    return { other: other ? known(x.for)?.shown || x.for : null, mine: !other || !known(x.for) };
  };
  const it = (x) => ({ ...x, ...whose(x), id: onMachine(x.id, m), machine: m, away });
  // A request waits for whom the turn is for, which can be somebody else than whom the session is for.
  const waits = (x) => { const w = whose({ for: x.request?.for }); return { waitsFor: w.mine ? null : w.other }; };
  const session = (x) => ({ ...it(x), ...waits(x), started_by: here(x.started_by, m) });
  const held = (x) => ({ sessions: x.sessions?.map(session), terminals: x.terminals?.map(it) });
  return {
    ...snap,
    shared,
    people: people.map((p) => ({ name: p.name, address: here(`user:${p.name}`, m), shown: p.shown, me: p.name === snap.you })),
    bots: snap.bots.map((b) => ({ ...b, ...held(b), machine: m, away, path: onMachine(b.path, m), main: onMachine(b.main, m) })),
    found_bots: snap.found_bots?.map((b) => ({ ...b, path: onMachine(b.path, m) })),
    groups: (snap.groups || []).map((g) => ({
      ...g, ...whose(g), machine: m, away, key: `group:${onMachine(g.name, m)}`,
      members: g.members.map((b) => ({ ...b, session: onMachine(b.session, m) })),
    })),
    projects: snap.projects.map((p) => ({
      ...p, ...held(p), machine: m, away, path: onMachine(p.path, m),
      workspaces: p.workspaces.map((w) => ({ ...w, ...whose(w), ...held(w), created_by: here(w.created_by, m) })),
    })),
  };
}

// Outside the sidebar, what is on another machine says so.
const Machine = ({ name }) => (name ? html`<span class="machine" data-testid="machine">${name}</span>` : null);

// ---------- the bridge ----------

// "Done" ends a session (`session_stop`), so it leaves the sidebar. A running turn or an open request would be
// lost, so then it asks first. A bot's main session has "Clear" instead. Resolves to an error text, or ''.
const canFinish = (s) => !!s && !s.main && s.state !== 'ended';
async function finish(s) {
  const theirs = !!s.other;
  const lost = s.activity === 'working' ? 'is working; its turn will be lost'
    : s.activity === 'waiting' ? 'is waiting on an answer; the request will be dropped' : '';
  const said = [theirs && `is ${s.other}’s`, lost].filter(Boolean).join(' and ');
  if (said && !await ask(`Session ${s.handle} ${said}. Mark it done?`, 'Mark it done')) return 'cancelled';
  const r = await op({ op: 'session_stop', id: s.id, theirs });
  return r.ok ? '' : r.error;
}

async function op(given) {
  const req = addressed(given);
  try {
    const r = await fetch('/api/op', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(req),
    });
    if (r.status === 401) return { ok: false, error: LOGIN, status: 401 };
    return made(req, { ...(await r.json()), status: r.status });
  } catch {
    return { ok: false, error: 'dk-web is not reachable', status: 0 };
  }
}

function stream(req, onMessage, onClose) {
  const ws = new WebSocket(`ws://${location.host}/api/stream`);
  ws.onopen = () => ws.send(JSON.stringify(addressed(req)));
  ws.onmessage = (e) => {
    let m;
    try { m = JSON.parse(e.data); } catch { return; }
    onMessage(m);
  };
  ws.onclose = onClose;
  return ws;
}

// A streamed request that ends with one `result` line (`ws_new`, `ws_add`, `ws_setup`, `project_new`): its `out` lines go to
// `onOut`, and the promise gives the result as `{ok, data}` or `{ok: false, error}`.
function streamResult(req, onOut) {
  return new Promise((resolve) => {
    let done = false;
    const finish = (r) => { if (!done) { done = true; resolve(r); } };
    const ws = stream(req, (m) => {
      if (m.type === 'out') onOut && onOut(m.text);
      else if (m.type === 'result') { finish(m.ok ? made(addressed(req), { ok: true, data: m.data }) : { ok: false, error: m.error }); ws.close(); }
      else if (m.type === 'fatal') finish({ ok: false, error: m.message });
    }, () => finish({ ok: false, error: 'the connection to dk-web closed before a result' }));
  });
}

// ---------- helpers ----------

// The workspace states sessions and terminals start in (docs/specs/projects.md, "States").
const startsIn = (state) => state === 'active' || state === 'setup_failed';
const WS_STATE_TITLE = {
  creating: 'being created, or left by a stopped dk serve: dk ws rm removes it',
  setting_up: 'setup is running',
  setup_failed: 'setup failed: dk ws show for its output, dk ws setup to run it again',
  deleting: 'being deleted, or a deletion stopped: dk ws rm continues it',
};

const RANK = { waiting: 2, working: 1, idle: 0 };
function busiest(sessions) {
  let best = 'idle';
  for (const s of sessions || []) if ((RANK[s.activity] || 0) > RANK[best]) best = s.activity;
  return best;
}

function Activity({ activity }) {
  if (activity === 'working') return html`<span class="act working" title="working"></span>`;
  if (activity === 'waiting') return html`<span class="act waiting" title="waiting for an answer"></span>`;
  return html`<span class="act"></span>`;
}

// ---------- icons (docs/specs/icons.md) ----------

// The bots and projects of the last snapshot, for icons far from the sidebar.
const Snap = createContext(null);
const Nav = createContext({ sessions: {}, open: () => {} }); // the sessions by ID, and how to open a tab

function luminance(hex) {
  const c = [1, 3, 5].map((i) => {
    const x = parseInt(hex.slice(i, i + 2), 16) / 255;
    return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}
// White when it reaches 4.5:1 against the colour, else white or black, whichever contrasts more.
function textOn(hex) {
  const l = luminance(hex) + 0.05;
  const white = 1.05 / l;
  return white >= 4.5 || white >= l / 0.05 ? '#fff' : '#000';
}

// Whose icon to draw, from a snapshot's bot or project.
const botOwner = (b) => ({ kind: 'bot', space: `bot:${botAt(b)}`, name: b.name || plain(b.path), icon: b.icon });
const projectOwner = (p) => ({ kind: 'project', space: `project:${p.path}`, name: p.name, icon: p.icon });
const findBot = (snap, name) => (snap?.bots || []).find((b) => botAt(b) === name && b.status === 'ok');
const findGroup = (snap, key) => (snap?.groups || []).find((g) => g.key === key);
const findProject = (snap, path) => (snap?.projects || []).find((p) => p.path === path);

function iconUrl(space, v) {
  const { space: at, on } = addressed({ space });
  return `/api/icon?${new URLSearchParams({ space: at, v, ...(on ? { on } : {}) })}`;
}

function Icon({ owner, size, title }) {
  const [broken, setBroken] = useState(null); // the token of an image that did not load
  const icon = owner?.icon;
  if (!icon) return null;
  const hint = [title, icon.problem].filter(Boolean).join('\n');
  return html`<span class=${`icon ${owner.kind}`} title=${hint || null} data-testid="icon"
      style=${{ '--size': `${size}px`, background: icon.color, color: textOn(icon.color) }}>
    ${icon.image && broken !== icon.image
      ? html`<img alt="" draggable=${false} onError=${() => setBroken(icon.image)}
          src=${iconUrl(owner.space, icon.image)} />`
      : html`<span class="t">${icon.text}</span>`}
    ${icon.problem && html`<span class="dot" data-testid="icon-problem"></span>`}
  </span>`;
}

// Who somebody is, in words: a person by the name they have on their docket, a bot or a session by its address.
const isMe = (snap, address) => !!snap?.people?.some((p) => p.me && p.address === address);
function called(snap, address) {
  if (!address?.startsWith('user:')) return address;
  const p = snap?.people?.find((x) => x.address === address);
  return p?.me ? 'you' : p?.shown || address.slice(5);
}
// The same, with whom it is for when that is somebody else.
const calledFor = (snap, address, x) => [called(snap, address), x.other && x.other !== called(snap, address) && `for ${x.other}`].filter(Boolean).join(' ');

// Who created or started something: a bot's icon, or the text.
function By({ who }) {
  const snap = useContext(Snap);
  const bot = who?.startsWith('bot:') && findBot(snap, who.slice(4));
  return bot ? html`<${Icon} owner=${botOwner(bot)} size=${13} title=${who} />` : called(snap, who);
}

function StateTag({ state }) {
  return ['interrupted', 'error', 'handed_over'].includes(state)
    ? html`<span class="state">${state.replace('_', ' ')}</span>`
    : null;
}

function blocksText(blocks) {
  return (blocks || []).map((b) => (b.type === 'text' ? b.text : `[${b.type}]`)).join('');
}

function requestSummary(r) {
  if (!r) return '';
  if (r.method === 'session/request_permission') return `Permission: ${r.params?.toolCall?.title || 'a tool call'}`;
  return `Question: ${r.params?.message || ''}`;
}

// Every session in a snapshot, by ID, with where it is (`where`, for the chat header) and whose icon it has.
function indexSessions(snap) {
  const map = {};
  if (!snap) return map;
  for (const b of snap.bots || []) {
    for (const s of b.sessions || []) {
      map[s.id] = { ...s, bot: botAt(b), owner: botOwner(b), where: [b.name, s.group ? `in ${s.group}` : s.handle],
        title: s.main ? b.name : s.group ? `${b.name} in ${s.group}` : `${b.name} · ${s.handle}` };
    }
  }
  for (const p of snap.projects || []) {
    for (const s of p.sessions || []) map[s.id] = { ...s, project: p.path, owner: projectOwner(p), where: [p.name, s.handle], title: `${p.name} · ${s.handle}` };
    for (const w of p.workspaces || []) {
      for (const s of w.sessions || []) {
        map[s.id] = { ...s, project: p.path, slug: w.slug, owner: projectOwner(p), where: [p.name, w.slug, s.handle], title: `${w.slug} · ${s.handle}` };
      }
    }
  }
  return map;
}

// Spike (docs/spikes/terminal.md): every terminal in a snapshot, by tab key (`term:<id>`), with a title.
function indexTerminals(snap) {
  const map = {};
  if (!snap) return map;
  for (const b of snap.bots || []) {
    for (const t of b.terminals || []) map[`term:${t.id}`] = { ...t, bot: botAt(b), owner: botOwner(b), where: [b.name, 'terminal'], title: `${b.name} · terminal` };
  }
  for (const p of snap.projects || []) {
    for (const t of p.terminals || []) map[`term:${t.id}`] = { ...t, project: p.path, owner: projectOwner(p), where: [p.name, 'terminal'], title: `${p.name} · terminal` };
    for (const w of p.workspaces || []) {
      for (const t of w.terminals || []) map[`term:${t.id}`] = { ...t, project: p.path, slug: w.slug, owner: projectOwner(p), where: [p.name, w.slug, 'terminal'], title: `${w.slug} · terminal` };
    }
  }
  return map;
}

const isTerm = (k) => k && k.startsWith('term:');
// A workspace's tab: `ws:<project path>/<slug>`; a slug has no `/`.
const wsKey = (project, slug) => `ws:${project}/${slug}`;
const isWs = (k) => k && k.startsWith('ws:');
const wsOf = (k) => { const i = k.lastIndexOf('/'); return { project: k.slice(3, i), slug: k.slice(i + 1) }; };
const isProject = (k) => k && k.startsWith('project:');
const isGroup = (k) => k && k.startsWith('group:');
const isChat = (k) => !!k && k !== 'needs' && k !== 'office' && !isTerm(k) && !isWs(k) && !isProject(k) && !isGroup(k);
// The space a tab is about, as the core's requests name it, or null for "Needs you", the office and what is gone.
function spaceOf(k, sessions, terminals) {
  if (isWs(k)) { const { project, slug } = wsOf(k); return { space: slug, project }; }
  if (isProject(k)) return { space: k };
  const x = sessions[k] || terminals[k];
  if (!x) return null;
  return x.bot ? { space: `bot:${x.bot}` } : x.slug ? { space: x.slug, project: x.project } : { space: `project:${x.project}` };
}
const modelName = (m) => (m ? m.name || m.id : '');

function loadTabs() {
  try {
    const v = JSON.parse(localStorage.getItem('dk-tabs') || '{}');
    return { tabs: Array.isArray(v.tabs) ? v.tabs : ['needs'], active: v.active || 'needs' };
  } catch {
    return { tabs: ['needs'], active: 'needs' };
  }
}

// ---------- the app ----------

function App() {
  const [own, setOwn] = useState(null); // this machine's snapshot
  const [machines, setMachines] = useState([]); // this machine and the linked ones, as `watch` lists them
  const [others, setOthers] = useState({}); // the linked machines' last snapshots by name: {snapshot, as_of}
  const [conn, setConn] = useState('connecting'); // connecting | up | down | login
  const [wasUp, setWasUp] = useState(false);
  const [appNotices, setAppNotices] = useState([]);
  const [click, setClick] = useState(null); // {session} of a clicked notification, until there is a snapshot
  const [gone, setGone] = useState(false); // the last click was for a session that is gone
  const [allowed, setAllowed] = useState(null); // whether macOS allows the app's notifications
  const dismissed = useRef([]); // the keys of the `notify` events I dismissed
  useEffect(() => {
    showAppNotice = () => setAppNotices((n) => [...n, ...queued.splice(0)]);
    showAppNotice();
    showAppClick = () => { if (clicked.length) setClick({ session: clicked.splice(0).pop() }); };
    showAppClick();
  }, []);
  useEffect(() => { if (conn === 'up') setWasUp(true); }, [conn]);
  const [notices, setNotices] = useState([]);
  const [done, setDone] = useState({}); // session ID -> {n: session.done events seen, data: the last one's data}
  const initial = useMemo(loadTabs, []);
  const [tabs, setTabs] = useState(initial.tabs);
  const [active, setActive] = useState(initial.active);
  // Where a command put the focus: a new object each time, for the tab that is active then. `request` is for an open
  // request rather than the text box, `notice` for an entry of "Needs you". The mouse leaves the focus alone.
  const [aim, setAim] = useState(null);
  const [popup, setPopup] = useState(null); // {go: true}, {pick: 'session' | 'terminal'} or {session: <space>}
  const pane = useRef(null);
  const tabBar = useRef(null);
  const lastNeed = useRef({ key: null, at: 0 }); // the entry ⌘J went to last, and its place

  useEffect(() => {
    let alive = true;
    let timer;
    let ws;
    const connect = async () => {
      const ping = await op({ op: 'ping' });
      if (!alive) return;
      if (ping.status === 401) { setConn('login'); return; }
      ws = stream(
        { op: 'watch', machines: true },
        (m) => {
          if (m.type === 'machines') {
            OWN = m.machines[0].name;
            setMachines(m.machines);
            setOthers((o) => Object.fromEntries(Object.entries(o).filter(([n]) => m.machines.some((x) => x.name === n))));
          } else if (m.type === 'snapshot' && m.machine) setOthers((o) => ({ ...o, [m.machine]: m }));
          else if (m.type === 'snapshot') { setOwn(m.snapshot); setConn('up'); }
          else if (m.type === 'fatal') setConn('down');
          else if (m.type === 'event') {
            const ev = m.event;
            const id = onMachine(ev.session?.id, m.machine);
            if (ev.event === 'notify') {
              setNotices((n) => [{ key: `${ev.time}-${Math.random()}`, event: eventKey(ev), time: ev.time, text: ev.data?.text, from: here(ev.data?.from, m.machine), whom: ev.for, space: ev.space, session: id, machine: m.machine }, ...n]);
            }
            if (ev.event === 'session.done' && ev.session) {
              setDone((d) => ({ ...d, [id]: { n: (d[id]?.n || 0) + 1, data: ev.data || {} } }));
            }
          }
        },
        () => {
          if (!alive) return;
          setConn((c) => (c === 'login' ? c : 'down'));
          timer = setTimeout(connect, RETRY_MS);
        },
      );
    };
    connect();
    return () => { alive = false; clearTimeout(timer); ws && ws.close(); };
  }, []);

  useEffect(() => {
    localStorage.setItem('dk-tabs', JSON.stringify({ tabs, active }));
  }, [tabs, active]);

  // One entry per machine, this one first; without linked machines, that is all there is.
  const sections = useMemo(() => {
    const mine = { name: OWN, snap: placed(own, null, false), state: 'connected' };
    return [mine, ...machines.slice(1).map((m) => {
      const away = m.state !== 'connected';
      return { ...m, away, as_of: others[m.name]?.as_of, machine: m.name, snap: placed(others[m.name]?.snapshot, m.name, away) };
    })];
  }, [own, machines, others]);
  // Everything on every machine. What is on another one names it, so nothing is mixed up.
  const snap = useMemo(() => own && {
    bots: sections.flatMap((x) => x.snap?.bots || []), projects: sections.flatMap((x) => x.snap?.projects || []),
    people: sections.flatMap((x) => x.snap?.people || []), groups: sections.flatMap((x) => x.snap?.groups || []),
  }, [sections]);
  const sessions = useMemo(() => indexSessions(snap), [snap]);
  const terminals = useMemo(() => indexTerminals(snap), [snap]);
  const waiting = Object.values(sessions).filter((s) => s.activity === 'waiting');
  const needs = waiting.filter((s) => !s.away && !s.waitsFor);
  // What waits for others is only listed (docs/specs/identities.md, "What needs you").
  const nameFor = (n) => {
    const on = sections.find((x) => (x.machine || null) === (n.machine || null))?.snap;
    const p = n.whom && on?.people?.find((x) => x.name === n.whom);
    return p && !p.me ? p.shown : null;
  };
  const told = notices.map((n) => ({ ...n, waitsFor: nameFor(n) }));
  const mineToRead = told.filter((n) => !n.waitsFor);

  const open = (key) => {
    setTabs((t) => (t.includes(key) ? t : [...t, key]));
    setActive(key);
    setAim(null);
  };
  // As `open`, from the keyboard or a notification: the focus goes along.
  const come = (key, at = {}) => { open(key); setAim({ ...at }); };
  const close = (...keys) => {
    setTabs((t) => {
      const next = t.filter((k) => !keys.includes(k));
      setActive((a) => (keys.includes(a) ? next[next.length - 1] || null : a));
      return next;
    });
  };
  const dismiss = (n) => {
    dismissed.current = [...dismissed.current, n.event].slice(-200);
    setNotices((all) => all.filter((x) => x.key !== n.key));
  };
  const needsCount = needs.length + mineToRead.length;
  // `looking` is the session whose chat is in the active tab; whether the window has the focus, the app knows.
  appState = (ok) => {
    setAllowed(ok);
    return { looking: sessions[active] ? active : null, needs: needsCount, dismissed: dismissed.current };
  };
  useEffect(() => {
    if (!click || !snap) return;
    const there = click.session && sessions[click.session];
    setGone(!!click.session && !there);
    setPopup(null);
    come(there ? click.session : 'needs', { request: true });
    setClick(null);
  }, [click, snap]);

  // ---------- the keyboard (docs/specs/app.md, "Keyboard") ----------

  const newTerminal = async (space) => {
    const r = await op({ op: 'term_new', ...space });
    if (r.ok) come(`term:${r.data.id}`); else tell(r.error);
  };
  const newIn = (what, space) => {
    if (!space) setPopup({ pick: what });
    else if (what === 'session') setPopup({ session: space });
    else newTerminal(space);
  };
  const tabAt = (i) => { if (tabs[i]) come(tabs[i]); };
  const step = (by) => { if (tabs.length) tabAt((tabs.indexOf(active) + by + tabs.length) % tabs.length); };
  // In a chat that waits, first its request; from there, or from elsewhere, the entry after the last one.
  const nextNeed = () => {
    const here = needs.some((s) => s.id === active);
    // On a card I just answered, the snapshot can still say that the chat waits.
    const card = document.activeElement?.closest('.chat .card');
    const over = card && (card.matches('.open') || !card.closest('.chat').querySelector('.card.open'));
    if (here && !over) { come(active, { request: true }); return; }
    const keys = [...needs.map((s) => s.id), ...mineToRead.map((n) => n.key)];
    if (!keys.length) { come('needs'); return; }
    const last = keys.indexOf(here ? active : lastNeed.current.key);
    // An entry that is gone left its place to the one after it.
    const at = (last < 0 ? lastNeed.current.at : last + 1) % keys.length;
    lastNeed.current = { key: keys[at], at };
    if (at < needs.length) come(keys[at], { request: true }); else come('needs', { notice: keys[at] });
  };
  // While the page asks something, a command does nothing; else it closes what an earlier one opened.
  const command = (f) => (...args) => {
    if (document.querySelector('dialog.ask')) return true;
    setPopup(null);
    return f(...args);
  };
  Object.assign(window.docketApp.commands, {
    goTo: command(() => { if (!popup) setPopup({ go: true }); }),
    next: command(nextNeed),
    needs: command(() => come('needs')),
    tab: command((n) => tabAt(n - 1)),
    lastTab: command(() => tabAt(tabs.length - 1)),
    left: command(() => step(-1)),
    right: command(() => step(1)),
    // False when there was nothing to close: the app then closes the window.
    closeTab: command(() => {
      if (popup) return true;
      if (!tabs.length) return false;
      close(active);
      setAim({});
      return true;
    }),
    newSession: command(() => newIn('session', spaceOf(active, sessions, terminals))),
    newTerminal: command(() => newIn('terminal', spaceOf(active, sessions, terminals))),
  });
  // In the app its menu has ⌘K. Capturing, so that a terminal does not take it first.
  useEffect(() => {
    if (APP_KEY) return undefined;
    const key = (e) => {
      if (!e.metaKey || e.ctrlKey || e.altKey || e.shiftKey || e.key.toLowerCase() !== 'k') return;
      e.preventDefault();
      e.stopPropagation();
      window.docketApp.commands.goTo();
    };
    addEventListener('keydown', key, true);
    return () => removeEventListener('keydown', key, true);
  }, []);
  // A chat, a group and a terminal take the focus themselves; in any other tab it is on the pane, so that Tab goes on in it.
  useEffect(() => {
    if (!aim || isTerm(active) || isChat(active) || isGroup(active)) return;
    const entry = aim.notice && [...pane.current.querySelectorAll('.entry')].find((e) => e.dataset.key === aim.notice);
    (entry || pane.current).focus();
  }, [aim]);
  useEffect(() => { tabBar.current?.querySelector('.active')?.scrollIntoView({ block: 'nearest', inline: 'nearest' }); }, [active]);
  const goThere = async (it) => {
    setPopup(null);
    if (popup.pick) newIn(popup.pick, it.space);
    else if (it.key) come(it.key);
    else {
      const r = await op({ op: 'bot_start', name: it.start });
      if (r.ok) come(r.data); else tell(r.error);
    }
  };
  const up = conn === 'up';
  // The linked machine a tab is on, when it cannot be reached.
  const awayOf = (k) => { const m = machineOf(k); return m ? sections.find((x) => x.machine === m && !x.away) ? null : { name: m, ...machines.find((x) => x.name === m) } : null; };
  const upOn = (k) => up && !awayOf(k);
  const down = conn === 'down';
  const banner = conn === 'login' ? LOGIN
    : down && APP_KEY ? html`${wasUp ? 'dk serve stopped.' : 'dk serve is not running.'}
        <a class="start" href=${appLink('start')} data-testid="start-serve">Start</a>`
    : down ? NOT_RUNNING : '';

  // The office shows this machine only.
  const ownSessions = useMemo(() => indexSessions(sections[0].snap), [sections]);
  const projectOf = (path) => { const p = findProject(snap, path); return p && projectOwner(p); };

  return html`<${Snap.Provider} value=${snap}><${Nav.Provider} value=${{ sessions, open }}>
    <div class="layout">
      <div class="banner" data-testid="banner">${banner}${appNotices.map((t, i) => html`
        <div class="app-notice" data-testid="app-notice">${t}
          <span class="x" title="Dismiss" onClick=${() => setAppNotices((n) => n.filter((_, j) => j !== i))}>×</span></div>`)}${(own?.mistakes || []).map((t) => html`
        <div class="app-notice" data-testid="mistake">${t}</div>`)}</div>
      <${Sidebar} sections=${own ? sections : null} active=${active} open=${open} close=${close} needsCount=${needsCount} up=${up} />
      <div class="main">
        <div class="tabs" ref=${tabBar}>
          ${tabs.map((k) => html`
            <div class=${`tab ${k === active ? 'active' : ''}`} onClick=${() => open(k)} key=${k} data-testid="tab">
              ${k === 'needs' ? 'Needs you'
                : k === 'office' ? 'Office'
                : isTerm(k) ? html`<${Icon} owner=${terminals[k]?.owner} size=${15} /> <span class="termicon">${'>_'}</span> ${terminals[k]?.title || `terminal ${plain(k).slice(5)}`}`
                : isWs(k) ? html`<${Icon} owner=${projectOf(wsOf(k).project)} size=${15} /> ${wsOf(k).slug}`
                : isGroup(k) ? html`<${Activity} activity=${busiest(findGroup(snap, k)?.members || [])} /> ${plain(k).slice(6)}`
                : isProject(k) ? html`<${Icon} owner=${projectOf(k.slice(8))} size=${15} /> ${k.slice(8).split('/').pop()}`
                : html`<${Icon} owner=${sessions[k]?.owner} size=${15} /> <${Activity} activity=${sessions[k]?.activity} /> ${sessions[k]?.title || plain(k).slice(0, 8)}`}
              <${Machine} name=${machineOf(k)} />
              <span class="x" title="Close" onClick=${(e) => { e.stopPropagation(); close(k); }}>×</span>
            </div>`)}
        </div>
        <div class="pane" ref=${pane} tabindex="-1">
          ${!active && html`<div class="empty">Pick a bot or a session on the left.</div>`}
          ${active === 'needs' && html`<${Needs} needs=${waiting} notices=${told} open=${open}
              dismiss=${dismiss} off=${APP_KEY && allowed === false} gone=${gone} forget=${() => setGone(false)} />`}
          ${tabs.filter((k) => k !== 'needs').map((k) => html`
            <div key=${k} style=${{ display: k === active ? 'contents' : 'none' }}>
              ${k === 'office'
                ? html`<${OfficeView} snap=${sections[0].snap} sessions=${ownSessions} needs=${needs.filter((s) => !s.machine)} notice=${mineToRead.find((n) => !n.machine)} up=${up} visible=${k === active} open=${open} />`
                : isTerm(k)
                ? html`<${TerminalView} id=${k.slice(5)} visible=${k === active} aim=${k === active ? aim : null} up=${upOn(k)} close=${() => close(k)} />`
                : isWs(k)
                ? html`<${WorkspaceView} ...${wsOf(k)} up=${upOn(k)} visible=${k === active} active=${active} open=${open} close=${close} />`
                : isGroup(k)
                ? html`<${GroupView} id=${k} group=${findGroup(snap, k)} aim=${k === active ? aim : null} up=${upOn(k)} away=${awayOf(k)} visible=${k === active} open=${open} close=${() => close(k)} />`
                : isProject(k)
                ? html`<${ProjectView} path=${k.slice(8)} up=${upOn(k)} visible=${k === active} open=${open} />`
                : html`<${Chat} id=${k} info=${sessions[k]} aim=${k === active ? aim : null} up=${upOn(k)} away=${awayOf(k)} close=${() => close(k)} doneTick=${done[k]?.n || 0} doneData=${done[k]?.data} />`}
            </div>`)}
        </div>
      </div>
      ${popup && (popup.session
        ? html`<${Popup} key="start" label=${`New session in ${popup.session.space.replace(/^project:.*\//, '')}${machineOf(popup.session.project || popup.session.space) ? ` on ${machineOf(popup.session.project || popup.session.space)}` : ''}`} close=${() => setPopup(null)}>
            <${NewSession} ...${popup.session.project ? { project: popup.session.project, slug: popup.session.space } : popup.session} main=${findBot(snap, popup.session.space.replace(/^bot:/, ''))?.main} up=${up}
              done=${(id) => { setPopup(null); come(id); }} /><//>`
        : html`<${Popup} key=${popup.pick || 'go'} label=${popup.pick ? `New ${popup.pick} in` : 'Go to'} close=${() => setPopup(null)}>
            <${GoTo} snap=${snap} spaces=${!!popup.pick} go=${goThere} /><//>`)}
    </div><//><//>`;
}

// ---------- go to, and a new session, over the page (docs/specs/app.md, "Keyboard") ----------

// Escape and a click beside it close it, and the focus goes back to where it was.
function Popup({ label, close, children }) {
  const box = useRef(null);
  const onClose = useRef(null);
  onClose.current = close;
  useLayoutEffect(() => {
    const d = box.current;
    const closed = () => onClose.current();
    d.addEventListener('close', closed);
    d.showModal();
    d.querySelector('input, textarea')?.focus();
    return () => { d.removeEventListener('close', closed); d.close(); };
  }, []);
  return html`<dialog class="popup" ref=${box} aria-label=${label} data-testid="popup"
      onKeyDown=${(e) => e.stopPropagation()} onClick=${(e) => { if (e.target === box.current) close(); }}>
    <div><h2>${label}</h2>${children}</div>
  </dialog>`;
}

// Everything "Go to" can choose, in the sidebar's order: `key` is its tab. A bot without a main session has none;
// choosing it starts one. `space` is set on what a session can start in.
function places(snap) {
  const list = [];
  const session = (s, where, owner) => list.push({ id: s.id, key: s.id, kind: 'session', where: [...where, s.handle], owner, activity: s.activity, more: s.harness });
  const terminal = (t, where, owner) => list.push({ id: `term:${t.id}`, key: `term:${t.id}`, kind: 'terminal', where: [...where, 'terminal'], owner });
  for (const b of snap?.bots || []) {
    if (b.status !== 'ok' || b.away) continue;
    const main = b.sessions.find((s) => s.main);
    const owner = botOwner(b);
    list.push({ id: `bot:${botAt(b)}`, key: main?.id, start: botAt(b), kind: 'bot', where: [b.name], owner, activity: main?.activity,
      more: main ? '' : 'starts its main session', space: { space: `bot:${botAt(b)}` } });
    for (const s of b.sessions) if (!s.main) session(s, s.group ? [b.name, `in ${s.group}`] : [b.name], owner);
    for (const t of b.terminals || []) terminal(t, [b.name], owner);
  }
  for (const g of snap?.groups || []) {
    if (!g.away) list.push({ id: g.key, key: g.key, kind: 'group', where: [g.name], activity: busiest(g.members), more: g.closed ? 'closed' : '' });
  }
  for (const p of snap?.projects || []) {
    if (p.away) continue;
    const owner = projectOwner(p);
    const id = `project:${p.path}`;
    list.push({ id, key: id, kind: 'project', where: [p.name], owner, space: p.available && { space: id } });
    for (const s of p.sessions || []) session(s, [p.name], owner);
    for (const t of p.terminals || []) terminal(t, [p.name], owner);
    for (const w of p.workspaces) {
      const key = wsKey(p.path, w.slug);
      list.push({ id: key, key, kind: 'workspace', where: [p.name, w.slug], owner, space: startsIn(w.state) && { space: w.slug, project: p.path } });
      for (const s of w.sessions) session(s, [p.name, w.slug], owner);
      for (const t of w.terminals || []) terminal(t, [p.name, w.slug], owner);
    }
  }
  for (const p of list) p.machine = p.space ? machineOf(p.space.project || p.space.space) || p.space.space.split('@')[1] : machineOf(p.id);
  return list;
}

// The places whose path has every word of `text`; first those whose own name starts with it, then has it.
function matching(list, text) {
  const q = text.trim().toLowerCase();
  const words = q.split(/\s+/);
  const rank = ({ where }) => {
    const name = where[where.length - 1].toLowerCase();
    return name.startsWith(q) ? 0 : name.includes(q) ? 1 : 2;
  };
  return list.filter(({ where, machine }) => { const path = [...where, machine].join(' ').toLowerCase(); return words.every((w) => path.includes(w)); })
    .sort((a, b) => rank(a) - rank(b));
}

function GoTo({ snap, spaces, go }) {
  const [text, setText] = useState('');
  const [picked, setPicked] = useState(null); // the ID of the chosen place; the first one until I move
  const list = useRef(null);
  const found = matching(places(snap).filter((p) => !spaces || p.space), text);
  const at = Math.max(0, found.findIndex((p) => p.id === picked));
  useEffect(() => { list.current.children[at]?.scrollIntoView({ block: 'nearest' }); }, [at, text]);
  const onKey = (e) => {
    if (e.isComposing || !found.length) return;
    const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (by) { e.preventDefault(); setPicked(found[(at + by + found.length) % found.length].id); }
    else if (e.key === 'Enter') { e.preventDefault(); go(found[at]); }
  };
  return html`
    <input role="combobox" aria-expanded="true" aria-controls="places" aria-activedescendant=${found.length ? `place-${at}` : null}
      placeholder="Part of a name" value=${text} data-testid="goto"
      onInput=${(e) => { setText(e.target.value); setPicked(null); }} onKeyDown=${onKey} />
    <div class="places" id="places" role="listbox" ref=${list}>
      ${found.map((p, i) => html`<div class=${`place ${i === at ? 'on' : ''}`} key=${p.id} id=${`place-${i}`} role="option"
          aria-selected=${i === at} onClick=${() => go(p)} data-testid="place">
        <${Icon} owner=${p.owner} size=${18} /><span class="name">${p.where.join(' › ')}</span><${Machine} name=${p.machine} />
        <${Activity} activity=${p.activity} /><span class="meta">${[p.kind, p.more].filter(Boolean).join(' · ')}</span></div>`)}
    </div>
    ${!found.length && html`<div class="meta">Nothing has that name.</div>`}`;
}

// ---------- sidebar ----------

function loadNames(key) {
  try { const v = JSON.parse(localStorage.getItem(key) || '[]'); return Array.isArray(v) ? v : []; } catch { return []; }
}

// What is on a shared machine for me or for everyone. A workspace of somebody else stays while a session in it is mine.
const onlyMine = (snap) => {
  const mine = (x) => x.mine;
  return {
    ...snap,
    bots: snap.bots.map((b) => ({ ...b, sessions: b.sessions?.filter((s) => s.main || s.mine), terminals: b.terminals?.filter(mine) })),
    groups: snap.groups.filter(mine),
    projects: snap.projects.map((p) => ({
      ...p, sessions: p.sessions?.filter(mine), terminals: p.terminals?.filter(mine),
      workspaces: p.workspaces.filter((w) => w.mine || w.sessions.some(mine) || w.terminals?.some(mine)),
    })),
  };
};

const clock = (t) => {
  const d = new Date(t);
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return d.toDateString() === new Date().toDateString() ? time : `${d.toLocaleDateString()} ${time}`;
};

function Sidebar({ sections, active, open, close, needsCount, up }) {
  const [folded, setFolded] = useState(() => loadNames('dk-folded'));
  useEffect(() => { localStorage.setItem('dk-folded', JSON.stringify(folded)); }, [folded]);
  const [filtered, setFiltered] = useState(() => loadNames('dk-mine')); // the machines where I see only what is mine
  // Saved with the click: an effect runs after the page is drawn, and a reload can come before it.
  const showOnly = (name, on) => {
    const next = [...filtered.filter((n) => n !== name), ...(on ? [name] : [])];
    localStorage.setItem('dk-mine', JSON.stringify(next));
    setFiltered(next);
  };
  if (!sections) return html`<div class="side"><div class="row meta">Connecting…</div></div>`;
  const several = sections.length > 1;
  return html`
    <div class="side">
      <div class=${`row needs ${active === 'needs' ? 'active' : ''}`} onClick=${() => open('needs')} data-testid="needs-row">
        <span class="name">Needs you</span>
        ${needsCount > 0 && html`<span class="count" data-testid="needs-count">${needsCount}</span>`}
      </div>
      <div class=${`row needs ${active === 'office' ? 'active' : ''}`} onClick=${() => open('office')} data-testid="office-row">
        <span class="name">Office</span>
      </div>
      ${sections.map((x) => {
        const only = !!x.snap?.shared && filtered.includes(x.name);
        const pick = (label, on) => html`<button class="mini" aria-pressed=${only === on}
          onClick=${() => showOnly(x.name, on)}>${label}</button>`;
        const work = html`${x.snap?.shared && html`<div class="whose" role="group" aria-label="Whose work" data-testid="whose">
            ${pick('Mine', true)}${pick('Everyone’s', false)}</div>`}
          <${Work} snap=${only ? onlyMine(x.snap) : x.snap} machine=${x.machine || null} active=${active} open=${x.away ? () => {} : open}
          close=${close} up=${up && !x.away} />`;
        // Alone, this machine needs no heading.
        if (!several) return html`<div key=${x.machine || ''}>${work}</div>`;
        const shut = folded.includes(x.name);
        return html`<${Section} x=${x} key=${x.machine || ''} shut=${shut}
          toggle=${() => setFolded(shut ? folded.filter((n) => n !== x.name) : [...folded, x.name])}>${work}<//>`;
      })}
    </div>`;
}

// One machine: its heading says how it is, and folds what is on it.
function Section({ x, shut, toggle, children }) {
  const all = [...(x.snap?.bots || []), ...(x.snap?.projects || []).flatMap((p) => [p, ...p.workspaces])].flatMap((y) => y.sessions || []);
  const state = !x.away ? '' : x.state === 'connecting' && !x.reason ? 'connecting' : 'away';
  return html`<section class=${`on ${x.away ? 'away' : ''}`} data-testid=${`machine-${x.name}`}>
    <button class="heading" aria-expanded=${!shut} onClick=${toggle} data-testid="machine-heading"
        title=${x.away ? x.reason || 'connecting' : ''}>
      <span class="fold">${shut ? '▸' : '▾'}</span><span class="name">${x.name}</span>
      ${shut && !x.away && html`<${Activity} activity=${busiest(all)} />`}
      ${state && html`<span class="how" data-testid="machine-state">${state}${x.as_of ? `, ${clock(x.as_of)}` : ''}</span>`}
    </button>
    ${x.away && x.reason && !shut && html`<div class="why" data-testid="machine-reason">${x.reason}</div>`}
    ${!shut && (x.snap ? html`<div class="work">${children}</div>` : !x.away && html`<div class="row meta">Connecting…</div>`)}
  </section>`;
}

// The bots and projects of one machine. The forms make what they make there.
function Work({ snap, machine, active, open, close, up }) {
  const [form, setForm] = useState(null); // what the open form is for: a new bot, workspace or session
  return html`
      <h3>Bots <button class="mini" disabled=${!up} title="New bot" data-testid="new-bot-button"
          onClick=${() => setForm(form === 'new-bot' ? null : 'new-bot')}>+</button></h3>
      ${form === 'new-bot' && html`<${NewBot} on=${machine} projects=${snap.projects} parent=${snap.new_in?.bots} up=${up} done=${() => setForm(null)} />`}
      ${snap.bots.length === 0 && !snap.found_bots?.length && form !== 'new-bot' && html`<div class="row meta">No bots yet.
        <button class="mini" disabled=${!up} onClick=${() => setForm('new-bot')} data-testid="first-bot">Make a bot</button></div>`}
      ${snap.bots.map((b) => html`<${BotRows} b=${b} active=${active} open=${open} up=${up} key=${b.path}
          formOpen=${form === `bot:${b.name}`} toggleForm=${() => setForm(form === `bot:${b.name}` ? null : `bot:${b.name}`)}
          closeForm=${() => setForm(null)} close=${close} />`)}
      ${snap.found_bots?.length > 0 && html`<${FoundBots} found=${snap.found_bots} dir=${snap.new_in?.bots} first=${snap.bots.length === 0} up=${up} />`}
      ${(snap.bots.length > 0 || snap.groups.length > 0) && html`
        <h3>Groups <button class="mini" disabled=${!up} title="New group" data-testid="new-group-button"
          onClick=${() => setForm(form === 'new-group' ? null : 'new-group')}>+</button></h3>`}
      ${form === 'new-group' && html`<${NewGroup} on=${machine} bots=${snap.bots} up=${up}
          done=${(name) => { setForm(null); open(`group:${onMachine(name, machine)}`); }} />`}
      ${snap.groups.filter((g) => !g.closed).map((g) => html`<${GroupRow} g=${g} active=${active} open=${open} key=${g.name} />`)}
      ${snap.groups.some((g) => g.closed) && html`<details class="found" data-testid="closed-groups">
        <summary>${snap.groups.filter((g) => g.closed).length} closed</summary>
        ${snap.groups.filter((g) => g.closed).map((g) => html`<${GroupRow} g=${g} active=${active} open=${open} key=${g.name} />`)}</details>`}
      <h3>Projects <button class="mini" disabled=${!up} title="New project" data-testid="new-project-button"
          onClick=${() => setForm(form === 'new-project' ? null : 'new-project')}>+</button></h3>
      ${form === 'new-project' && html`<${NewProject} on=${machine} parent=${snap.new_in?.projects} up=${up}
          done=${(path) => { setForm(null); open(`project:${path}`); }} />`}
      ${snap.projects.length === 0 && form !== 'new-project' && html`<div class="row meta">No projects yet.
        <button class="mini" disabled=${!up} onClick=${() => setForm('new-project')} data-testid="first-project">Make a project</button></div>`}
      ${snap.projects.map((p) => html`
        <div key=${p.path}>
          <div class=${`row l1 ${active === `project:${p.path}` ? 'active' : ''}`} title=${plain(p.path)} data-testid=${`project-${p.name}`}
              onClick=${() => open(`project:${p.path}`)}>
            ${p.available && html`<${Activity} activity=${busiest(p.sessions || [])} />`}
            <${Icon} owner=${projectOwner(p)} size=${18} />
            <span class="name">${p.name}</span>
            ${!p.available && html`<span class="meta">unavailable</span>`}
            ${p.available && html`<span class="acts"><${TermButton} req=${{ space: `project:${p.path}` }} up=${up} open=${open} />
              <button class="mini" disabled=${!up} title="New workspace" data-testid="new-workspace-button"
                onClick=${(e) => { e.stopPropagation(); setForm(form === `ws:${p.path}` ? null : `ws:${p.path}`); }}>+</button></span>`}
          </div>
          ${form === `ws:${p.path}` && html`<${NewWorkspace} project=${p.path} up=${up} done=${() => setForm(null)} />`}
          ${(p.sessions || []).map((s) => html`<${SessionRow} s=${s} cls="l2" active=${active} open=${open} close=${close} up=${up} key=${s.id} />`)}
          ${(p.terminals || []).map((t) => html`<${TermRow} t=${t} cls="l2" active=${active} open=${open} key=${t.id} />`)}
          ${p.workspaces.map((w) => html`
            <div key=${w.slug}>
              <div class=${`row l2 ${active === wsKey(p.path, w.slug) ? 'active' : ''}`} title=${w.title || w.slug} data-testid=${`ws-${w.slug}`}
                  onClick=${() => open(wsKey(p.path, w.slug))}>
                <${Activity} activity=${busiest(w.sessions)} />
                <span class="name">${w.slug}</span>
                ${w.state !== 'active' && html`<span class=${`meta ws-state ${w.state}`} data-testid="ws-state"
                    title=${WS_STATE_TITLE[w.state] || ''}>${w.state.replace('_', ' ')}</span>`}
                ${w.created_by?.startsWith('bot:') && html`<span class="meta"><${By} who=${w.created_by} /></span>`}
                ${w.other && html`<span class="meta" data-testid="for">${w.other}</span>`}
                ${startsIn(w.state) && html`<span class="acts"><${TermButton} req=${{ space: w.slug, project: p.path }} up=${up} open=${open} />
                  <button class="mini" disabled=${!up} title="New session"
                    onClick=${(e) => { e.stopPropagation(); setForm(form === `${p.path}/${w.slug}` ? null : `${p.path}/${w.slug}`); }}>+</button></span>`}
              </div>
              <${Prs} prs=${w.prs} />
              ${form === `${p.path}/${w.slug}` && html`<${NewSession} project=${p.path} slug=${w.slug} up=${up}
                  done=${(id) => { setForm(null); open(id); }} />`}
              ${w.sessions.map((s) => html`<${SessionRow} s=${s} cls="l3" active=${active} open=${open} close=${close} up=${up} key=${s.id} />`)}
              ${(w.terminals || []).map((t) => html`<${TermRow} t=${t} cls="l3" active=${active} open=${open} key=${t.id} />`)}
            </div>`)}
        </div>`)}`;
}

function SessionRow({ s, cls, active, open, close, up, label }) {
  const snap = useContext(Snap);
  const [busy, setBusy] = useState(false);
  const done = async (e) => {
    e.stopPropagation();
    setBusy(true);
    const err = await finish(s);
    setBusy(false);
    if (!err) close(s.id); else if (err !== 'cancelled') tell(err);
  };
  return html`
    <div class=${`row ${cls} ${active === s.id ? 'active' : ''}`} onClick=${() => open(s.id)} data-testid=${`session-${s.id}`}
        title=${`${s.harness}${s.model ? ` · ${modelName(s.model)}` : ''} · started by ${calledFor(snap, s.started_by, s)}\n${(s.launcher || []).join(' ')}`}>
      <${Activity} activity=${s.activity} />
      <span class="name">${label || (s.group ? `in ${s.group}` : s.handle)}</span>
      <${StateTag} state=${s.state} />
      <span class="meta">${s.harness} · <${By} who=${s.started_by} />${s.other && s.other !== called(snap, s.started_by) && html` <span data-testid="for">for ${s.other}</span>`}</span>
      ${canFinish(s) && html`<span class="acts"><button class="mini" disabled=${!up || busy} title="Done: end this session"
          onClick=${done} data-testid="session-done">✓</button></span>`}
    </div>`;
}

// Bots in bots_dir that docket does not list (docs/specs/onboarding.md, "The GUI"): unfolded when there are no others.
function FoundBots({ found, dir, first, up }) {
  const [shown, setShown] = useState(first);
  return html`
    <details class="found" open=${shown} onToggle=${(e) => setShown(e.currentTarget.open)} data-testid="found-bots">
      <summary title=${dir}>${found.length} ${found.length === 1 ? 'bot' : 'bots'} not added yet</summary>
      ${found.map((b) => html`<${FoundBot} b=${b} up=${up} key=${b.path} />`)}
    </details>`;
}

function FoundBot({ b, up }) {
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  // Once added, the next snapshot lists it as a bot and this row goes.
  const add = async () => {
    setBusy(true); setErr('');
    const r = await op({ op: 'bot_add', path: b.path });
    setBusy(false);
    if (!r.ok) setErr(r.error);
  };
  return html`
    <div class="row l1" title=${plain(b.path)} data-testid=${`found-${b.name}`}>
      <span class="name">${b.name}</span>
      <button class="mini" disabled=${!up || busy} onClick=${add}>Add</button>
    </div>
    ${err && html`<div class="row l2 state">${err}</div>`}`;
}

function BotRows({ b, active, open, close, up, formOpen, toggleForm, closeForm }) {
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  // "Clear" asks first; leaving the row, with the pointer and with the focus, takes the question back.
  const [asking, setAsking] = useState(false);
  const row = useRef(null);
  const no = useRef(null);
  useEffect(() => { if (asking) no.current?.focus(); }, [asking]);
  const left = () => setTimeout(() => {
    const el = row.current;
    if (!el || !(el.matches(':hover') || el.contains(document.activeElement))) setAsking(false);
  });
  if (b.status !== 'ok') {
    return html`<div class="row l1" title=${JSON.stringify(b.reason)}><${Activity} /><${Icon} owner=${botOwner(b)} size=${18} /><span class="name">${b.name || plain(b.path)}</span><span class="meta">${b.status}</span></div>`;
  }
  const main = b.sessions.find((s) => s.main);
  const act = async (req) => {
    setBusy(true); setErr('');
    const r = await op(req);
    setBusy(false);
    if (r.ok) open(r.data); else setErr(r.error);
  };
  return html`
    <div>
      <div class=${`row l1 ${main && active === main.id ? 'active' : ''}`} onClick=${() => main && open(main.id)} title=${plain(b.path)} data-testid=${`bot-${b.name}`}
          ref=${row} onMouseLeave=${() => setAsking(false)} onfocusout=${left}>
        <${Activity} activity=${busiest(b.sessions)} />
        <${Icon} owner=${botOwner(b)} size=${18} />
        <span class="name">${b.name}</span>
        <span class=${`acts ${asking ? 'asking' : ''}`}>${asking ? html`
          <span data-testid="clear-question">Clear main session?</span>
          <button class="mini" disabled=${!up || busy}
              onClick=${(e) => { e.stopPropagation(); setAsking(false); act({ op: 'bot_clear', name: botAt(b) }); }}>Yes</button>
          <button class="mini" ref=${no} onClick=${(e) => { e.stopPropagation(); setAsking(false); }}>No</button>` : html`
        ${!main && html`<button class="mini" disabled=${!up || busy} onClick=${(e) => { e.stopPropagation(); act({ op: 'bot_start', name: botAt(b) }); }}>Start</button>`}
        ${main && html`<button class="mini" disabled=${!up || busy} title="Start a new main session"
            onClick=${(e) => { e.stopPropagation(); setAsking(true); }}>Clear</button>`}
        <${TermButton} req=${{ space: `bot:${botAt(b)}` }} up=${up} open=${open} />
        <button class="mini" disabled=${!up} title="New session with this bot" data-testid="new-bot-session"
            onClick=${(e) => { e.stopPropagation(); toggleForm(); }}>+</button>`}</span>
      </div>
      ${err && html`<div class="row l2 state">${err}</div>`}
      ${formOpen && html`<${NewSession} space=${`bot:${botAt(b)}`} main=${main?.id} up=${up}
          done=${(id) => { closeForm(); open(id); }} />`}
      ${b.sessions.filter((s) => !s.main).map((s) => html`<${SessionRow} s=${s} cls="l2" active=${active} open=${open} close=${close} up=${up} key=${s.id} />`)}
      ${(b.terminals || []).map((t) => html`<${TermRow} t=${t} cls="l2" active=${active} open=${open} key=${t.id} />`)}
    </div>`;
}

// ---------- PRs (docs/specs/prs.md) ----------

function Prs({ prs }) {
  const repos = Object.entries(prs?.repos || {});
  const items = repos.filter(([, r]) => r.error).map(([repo, r]) =>
    html`<span class="pr err" title=${r.error} key=${repo}>${repo}: forge error</span>`);
  for (const pr of prs?.prs || []) {
    const state = pr.draft && pr.state === 'open' ? 'draft' : pr.state;
    const open = pr.state === 'open';
    const checks = open && { pass: '✓', fail: '✗', pending: '…' }[pr.checks];
    const label = repos.length > 1 && pr.repo ? `${pr.repo}#${pr.number}` : `#${pr.number}`;
    const words = [state, open && pr.review?.replace('_', ' '), checks && `checks ${pr.checks}`].filter(Boolean).join(' · ');
    const seen = pr.seen ? `seen ${new Date(pr.seen).toLocaleString()}` : 'not seen yet';
    items.push(html`<a class=${`pr ${state}`} href=${pr.url} target="_blank" rel="noopener" key=${pr.url} data-testid="pr"
        title=${[pr.title, words, seen, pr.error].filter(Boolean).join('\n')}>${label} ${state}${checks && html` <span class=${`checks ${pr.checks}`}>${checks}</span>`}</a>`);
  }
  if (items.length === 0) return null;
  return html`<div class="prs">${items}</div>`;
}

// ---------- a spike: terminals (docs/spikes/terminal.md) ----------

function TermButton({ req, up, open, label = '>_' }) {
  const [busy, setBusy] = useState(false);
  const start = async (e) => {
    e.stopPropagation();
    setBusy(true);
    const r = await op({ op: 'term_new', ...req });
    setBusy(false);
    if (r.ok) open(`term:${r.data.id}`); else tell(r.error);
  };
  return html`<button class="mini" disabled=${!up || busy} title="New terminal" onClick=${start} data-testid="new-terminal">${label}</button>`;
}

function TermRow({ t, cls, active, open }) {
  const key = `term:${t.id}`;
  return html`
    <div class=${`row ${cls} ${active === key ? 'active' : ''}`} onClick=${() => open(key)} data-testid=${`terminal-${t.id}`}>
      <span class="termicon">${'>_'}</span>
      <span class="name">terminal</span>
      <span class="meta">${plain(t.id)}</span>
    </div>`;
}

let ghostty = null;
function loadGhostty() {
  if (!ghostty) ghostty = import('/vendor/ghostty-web.js').then(async (m) => { await m.init(); return m; });
  return ghostty;
}

// ghostty-web draws each row's background at whole CSS pixels, scaled by the device pixel ratio it reads when the
// terminal opens. At a fractional ratio (browser zoom, scaled displays) row edges fall between device pixels and
// leave faint lines between rows. So the terminal opens at the next whole ratio, and the browser scales the
// finished canvas down evenly.
function openAtWholePixelRatio(t, el) {
  const real = window.devicePixelRatio || 1;
  if (Number.isInteger(real)) return t.open(el);
  const own = Object.getOwnPropertyDescriptor(window, 'devicePixelRatio');
  Object.defineProperty(window, 'devicePixelRatio', { configurable: true, get: () => Math.ceil(real) });
  try {
    return t.open(el);
  } finally {
    if (own) Object.defineProperty(window, 'devicePixelRatio', own);
    else delete window.devicePixelRatio;
  }
}

function bytesOf(b64) {
  const s = atob(b64);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}

function TerminalView({ id, visible, aim, up, close }) {
  const box = useRef(null);
  const term = useRef(null);
  const fit = useRef(null);
  const ws = useRef(null);
  const [status, setStatus] = useState('connecting'); // connecting | up | down | exited | gone
  const [msg, setMsg] = useState('');

  useEffect(() => {
    let alive = true;
    let done = false; // the terminal is over: no reconnects
    let timer;
    const send = (v) => { const w = ws.current; if (w && w.readyState === 1) w.send(JSON.stringify(v)); };
    const sendSize = () => term.current && send({ type: 'resize', cols: term.current.cols, rows: term.current.rows });
    (async () => {
      let g;
      try { g = await loadGhostty(); } catch (e) { setStatus('gone'); setMsg(`cannot load the terminal: ${e}`); return; }
      if (!alive) return;
      const t = new g.Terminal({
        fontSize: 13,
        fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
        cursorBlink: true,
        scrollback: 10000,
        theme: { background: '#161616', foreground: '#e6e6e6', cursor: '#e6e6e6' },
      });
      const f = new g.FitAddon();
      t.loadAddon(f);
      openAtWholePixelRatio(t, box.current);
      term.current = t; fit.current = f;
      try { f.fit(); } catch {}
      f.observeResize();
      t.onData((d) => send({ type: 'input', data: d }));
      t.onResize(() => sendSize());
      const connect = () => {
        if (!alive || done) return;
        setStatus('connecting');
        ws.current = stream(
          { op: 'term_attach', id },
          (m) => {
            if (m.type === 'attached') { t.reset(); setStatus('up'); setMsg(''); sendSize(); }
            else if (m.type === 'output') t.write(bytesOf(m.data));
            else if (m.type === 'reset') t.reset();
            else if (m.type === 'exit') { done = true; setStatus('exited'); setMsg(`The shell exited${m.code != null ? ` with ${m.code}` : ''}.`); }
            else if (m.type === 'fatal' && m.retry) setMsg(m.message);
            else if (m.type === 'fatal' && !m.message.startsWith(NOT_RUNNING)) { done = true; setStatus('gone'); setMsg(m.message); }
          },
          () => {
            if (!alive || done) return;
            setStatus('down');
            timer = setTimeout(connect, RETRY_MS);
          },
        );
      };
      connect();
    })();
    return () => {
      alive = false;
      clearTimeout(timer);
      ws.current && ws.current.close();
      fit.current && fit.current.dispose();
      term.current && term.current.dispose();
    };
  }, [id]);

  useEffect(() => {
    if (!visible || !term.current) return;
    requestAnimationFrame(() => { try { fit.current.fit(); } catch {} term.current.focus(); });
  }, [visible, status]);
  useEffect(() => { if (aim) term.current?.focus(); }, [aim]);
  // The terminal would take ⌘ keys for the shell and mark them as handled, so the app's menu would never get them.
  // It keeps those it uses itself: ⌘C and ⌘V.
  useEffect(() => {
    const el = box.current;
    const key = (e) => { if (e.metaKey && e.code !== 'KeyC' && e.code !== 'KeyV') e.stopPropagation(); };
    el.addEventListener('keydown', key, true);
    return () => el.removeEventListener('keydown', key, true);
  }, []);

  const kill = async () => { await op({ op: 'term_kill', id }); };
  return html`
    <div class="termwrap" data-testid="terminal">
      <div class="termbar">
        <${Machine} name=${machineOf(id)} />
        <span class=${`termstatus ${status}`} data-testid="terminal-status">${status}</span>
        <span class="meta">${msg}</span>
        <span class="spacer"></span>
        ${(status === 'exited' || status === 'gone')
          ? html`<button class="mini" onClick=${close}>Close tab</button>`
          : html`<button class="mini" disabled=${!up} onClick=${kill} title="End the shell">Kill</button>`}
      </div>
      <div class="term" ref=${box} onClick=${() => term.current && term.current.focus()}></div>
    </div>`;
}

// The harnesses a space can use (`harness_ls`), for the new session form and the project view.
function useHarnesses(req, up) {
  const [h, setH] = useState(null);
  const key = JSON.stringify(req);
  useEffect(() => {
    if (!up) return;
    let alive = true;
    op({ op: 'harness_ls', ...req }).then((r) => { if (alive) setH(r.ok ? r.data : { error: r.error }); });
    return () => { alive = false; };
  }, [key, up]);
  return h;
}

const OTHER = '\u0000other';

// The harness for something new: '' is the default. `value` is {choice, other}.
const harnessOf = ({ choice, other }) => (choice === OTHER ? other.trim() : choice);
function HarnessSelect({ hs, value, onChange }) {
  const { choice, other } = value;
  const list = hs?.harnesses || [];
  const shown = choice === '' ? list.find((h) => h.default) : list.find((h) => h.name === choice);
  return html`
    <select value=${choice} onChange=${(e) => onChange({ choice: e.target.value, other })} data-testid="harness">
      <option value="">${hs?.default ? `Default: ${hs.default}` : 'Default harness'}</option>
      ${list.map((h) => html`<option value=${h.name} key=${h.name}>${h.name} (${h.source})</option>`)}
      <option value=${OTHER}>Other…</option>
    </select>
    ${choice === OTHER && html`<input placeholder="Harness name" value=${other} onInput=${(e) => onChange({ choice, other: e.target.value })} data-testid="harness-other" />`}
    ${choice !== OTHER && shown && html`<div class="launcher" data-testid="launcher">${shown.acp ? shown.acp.join(' ') : shown.error}</div>`}
    ${hs?.error && html`<div class="state">${hs.error}</div>`}`;
}

// A typed name as the core stores it (src/names.rs, `slug`).
const slugOf = (s) => s.toLowerCase().replace(/[^a-z0-9._-]+/g, '-').replace(/^-+|-+$/g, '');

// The folder a new bot or project will be made in: `into` is the parent typed under "More", else the setting's.
function NewFolder({ name, into, parent, setting }) {
  const at = into.trim() || parent;
  if (!at) return html`<div class="state">${setting} in config.toml cannot be used; it must be absolute or start with ~/</div>`;
  return html`<div class="folder" data-testid="new-folder">${at.replace(/\/+$/, '')}/${slugOf(name) || '…'}</div>`;
}

function NewBot({ on, projects, parent, up, done }) {
  const hs = useHarnesses({ user: true, on }, up);
  const [name, setName] = useState('');
  const [role, setRole] = useState('');
  const [into, setInto] = useState('');
  const [project, setProject] = useState('');
  const [harness, setHarness] = useState({ choice: '', other: '' });
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async (e) => {
    e.preventDefault();
    setBusy(true); setErr('');
    const req = { op: 'bot_new', on, name: name.trim() };
    if (role.trim()) req.role = role;
    if (into.trim()) req.in = into.trim();
    if (project) req.project = project;
    if (harnessOf(harness)) req.harness = harnessOf(harness);
    const r = await op(req);
    setBusy(false);
    if (r.ok) done(); else setErr(r.error);
  };
  return html`
    <form onSubmit=${submit} data-testid="new-bot">
      <input placeholder="Name" value=${name} onInput=${(e) => setName(e.target.value)} data-testid="bot-name" />
      <textarea rows="5" placeholder="Role: what it does, for whom, and what it may do on its own" value=${role}
        onInput=${(e) => setRole(e.target.value)} data-testid="bot-role"></textarea>
      ${name.trim() && !role.trim() && html`<div class="meta" data-testid="no-role">Without a role, the bot will not know what it is for.</div>`}
      <${NewFolder} name=${name} into=${into} parent=${parent} setting="bots_dir" />
      <details><summary>More</summary>
        <input placeholder="Make it in another folder" value=${into} onInput=${(e) => setInto(e.target.value)} data-testid="bot-folder" />
        <select value=${project} onChange=${(e) => setProject(e.target.value)} data-testid="bot-project">
          <option value="">No project</option>
          ${projects.filter((p) => p.available).map((p) => html`<option value=${p.path} key=${p.path}>${p.name}</option>`)}
        </select>
        <${HarnessSelect} hs=${hs} value=${harness} onChange=${setHarness} />
      </details>
      <button class="primary" disabled=${!up || busy || !name.trim()}>Create bot</button>
      ${err && html`<div class="state">${err}</div>`}
    </form>`;
}

// What went wrong while a new project's repositories were cloned, by its path, until it is dismissed or cloned.
const cloneProblems = new Map();

function NewProject({ on, parent, up, done }) {
  const [from, setFrom] = useState('urls'); // urls | folder
  const [name, setName] = useState('');
  const [urls, setUrls] = useState('');
  const [into, setInto] = useState('');
  const [folder, setFolder] = useState('');
  const [lines, setLines] = useState([]);
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async (e) => {
    e.preventDefault();
    const sources = urls.split('\n').map((l) => l.trim()).filter(Boolean);
    const not = sources.find((x) => !isUrl(x));
    if (from === 'urls' && not) { setErr(`Not a URL: ${not}`); return; }
    setBusy(true); setErr(''); setLines([]);
    if (from === 'folder') {
      const r = await op({ op: 'project_add', on, path: folder.trim() });
      setBusy(false);
      if (r.ok) done(r.data.path); else setErr(r.error);
      return;
    }
    const req = { op: 'project_new', on, name: name.trim(), sources };
    if (into.trim()) req.in = into.trim();
    // It runs in dk serve and goes on if this form closes.
    const r = await streamResult(req, (l) => setLines((ls) => [...ls, l]));
    setBusy(false);
    if (!r.ok) { setErr(r.error); return; }
    if (r.data.problem) cloneProblems.set(r.data.path, r.data.problem);
    done(r.data.path);
  };
  const way = (v, text) => html`<label class="check"><input type="radio" name="from" checked=${from === v} disabled=${busy}
    onChange=${() => { setFrom(v); setErr(''); }} data-testid=${`from-${v}`} /> ${text}</label>`;
  return html`
    <form onSubmit=${submit} data-testid="new-project">
      ${way('urls', 'From git URLs')}
      ${way('folder', 'From a folder')}
      ${from === 'urls' ? html`
        <input placeholder="Name" value=${name} onInput=${(e) => setName(e.target.value)} data-testid="project-name" />
        <textarea rows="3" placeholder="Git URLs, one per line" value=${urls} onInput=${(e) => setUrls(e.target.value)} data-testid="project-urls"></textarea>
        <${NewFolder} name=${name} into=${into} parent=${parent} setting="projects_dir" />
        <details><summary>More</summary>
          <input placeholder="Make it in another folder" value=${into} onInput=${(e) => setInto(e.target.value)} data-testid="project-into" />
        </details>`
      : html`
        <input placeholder="Folder, from the home folder" value=${folder} onInput=${(e) => setFolder(e.target.value)} data-testid="project-folder" />
        <div class="meta">A clone, or a folder with clones in it. It stays where it is.</div>`}
      <button class="primary" disabled=${!up || busy || !(from === 'urls' ? name : folder).trim()}>${busy ? 'Creating…' : 'Create project'}</button>
      ${busy && lines.length > 0 && html`<div class="meta" data-testid="project-progress">${lines.join('\n')}</div>`}
      ${err && html`<div class="state">${err}</div>`}
    </form>`;
}

function NewSession({ project, slug, space, main, up, done }) {
  const where = space ? { space } : { space: slug, project };
  const hs = useHarnesses(where, up);
  const [prompt, setPrompt] = useState('');
  const [harness, setHarness] = useState({ choice: '', other: '' });
  const [fork, setFork] = useState(false);
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async (e) => {
    e.preventDefault();
    setBusy(true); setErr('');
    const req = { op: 'session_new', ...where };
    if (prompt.trim()) req.prompt = prompt;
    if (fork && main) req.fork = main;
    else if (harnessOf(harness)) req.harness = harnessOf(harness);
    const r = await op(req);
    setBusy(false);
    if (r.ok) done(r.data); else setErr(r.error);
  };
  return html`
    <form onSubmit=${submit} data-testid="new-session">
      <textarea rows="3" placeholder="Prompt (optional)" value=${prompt} onInput=${(e) => setPrompt(e.target.value)}></textarea>
      ${main && html`<label class="check"><input type="checkbox" checked=${fork} onChange=${(e) => setFork(e.target.checked)} data-testid="fork-main" />
        Fork the main session</label>`}
      ${!(fork && main) && html`<${HarnessSelect} hs=${hs} value=${harness} onChange=${setHarness} />`}
      <button class="primary" disabled=${!up || busy}>Start session</button>
      ${err && html`<div class="state">${err}</div>`}
    </form>`;
}

function NewWorkspace({ project, up, done }) {
  const [info, setInfo] = useState(null);
  const [slug, setSlug] = useState('');
  const [title, setTitle] = useState('');
  const [repos, setRepos] = useState([]);
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    op({ op: 'project_show', project }).then((r) => {
      if (!r.ok) { setErr(r.error); return; }
      setInfo(r.data);
      const cloned = r.data.repos.filter((x) => x.cloned);
      if (cloned.length === 1) setRepos([cloned[0].name]);
    });
  }, [project]);
  const toggle = (n) => setRepos((rs) => (rs.includes(n) ? rs.filter((x) => x !== n) : [...rs, n]));
  const submit = async (e) => {
    e.preventDefault();
    setBusy(true); setErr('');
    const req = { op: 'ws_new', project, slug: slug.trim(), repos: repos.map((repo) => ({ repo })) };
    if (title.trim()) req.title = title.trim();
    // Creation runs in dk serve and goes on if this form closes; it answers once the workspace is set up.
    const r = await streamResult(req);
    setBusy(false);
    if (r.ok) done(); else setErr(r.error);
  };
  return html`
    <form onSubmit=${submit} data-testid="new-workspace">
      <input placeholder="Slug (also the branch name)" value=${slug} onInput=${(e) => setSlug(e.target.value)} data-testid="ws-slug" />
      <input placeholder="Title (optional)" value=${title} onInput=${(e) => setTitle(e.target.value)} />
      ${info && info.repos.length === 0 && html`<div class="meta">No repositories yet: dk repo add</div>`}
      ${info && info.repos.map((r) => html`
        <label class="check" key=${r.name}><input type="checkbox" disabled=${!r.cloned} checked=${repos.includes(r.name)} onChange=${() => toggle(r.name)} />
          ${r.name}${r.cloned ? '' : ' (not cloned)'}</label>`)}
      <button class="primary" disabled=${!up || busy || !slug.trim() || repos.length === 0}>
        ${busy ? 'Creating and setting up…' : 'Create workspace'}</button>
      ${err && html`<div class="state">${err}</div>`}
    </form>`;
}

// ---------- project details ----------

function ProjectView({ path, up, visible, open }) {
  const [info, setInfo] = useState(null);
  const [err, setErr] = useState('');
  const [newSession, setNewSession] = useState(false);
  const [addRepo, setAddRepo] = useState(false);
  const [icon, setIcon] = useState(null);
  const [problem, setProblem] = useState(cloneProblems.get(path) || '');
  const [cloning, setCloning] = useState('');
  const said = (text) => { if (text) cloneProblems.set(path, text); else cloneProblems.delete(path); setProblem(text); };
  const clone = async (repo) => {
    setCloning(repo);
    const r = await op({ op: 'repo_clone', project: path, repos: [repo] });
    setCloning('');
    said(!r.ok ? r.error : r.exit ? r.data : '');
    load();
  };
  const load = async () => {
    const [r, i] = await Promise.all([op({ op: 'project_show', project: path }), op({ op: 'icon_show', space: `project:${path}` })]);
    if (r.ok) { setInfo(r.data); setErr(''); } else setErr(r.error);
    if (i.ok) setIcon(i.data);
  };
  // Configuration is re-read on every use, so show it fresh each time the tab is shown.
  const project = findProject(useContext(Snap), path);
  const drawn = JSON.stringify(project?.icon);
  useEffect(() => { if (visible && up) load(); }, [path, visible, up, drawn]);
  if (err) return html`<div class="empty state">${err}</div>`;
  if (!info) return html`<div class="empty">${up ? 'Loading…' : 'Not connected.'}</div>`;
  // An unreadable project has no harnesses to show.
  const hs = info.harnesses || { default: '—', harnesses: [] };
  return html`
    <div class="details" data-testid="project-view">
      <h2>${project && html`<${Icon} owner=${projectOwner(project)} size=${40} />`} ${info.name} <${Machine} name=${machineOf(path)} /> <button class="mini" onClick=${load} title="Read the configuration again">Reload</button>
        <button class="mini" disabled=${!up} onClick=${() => setNewSession(!newSession)} data-testid="new-project-session"
            title="A session in the project folder">New session</button>
        <${TermButton} req=${{ space: `project:${path}` }} up=${up} open=${open} label="New terminal" /></h2>
      ${newSession && html`<${NewSession} space=${`project:${path}`} up=${up}
          done=${(id) => { setNewSession(false); open(id); }} />`}
      ${problem && html`<div class="state error" data-testid="clone-problem">${problem}</div>`}
      <table>
        <tr><th>Folder</th><td><code>${info.path}</code></td></tr>
        <tr><th>Configured in</th><td><code data-testid="project-config">${info.config}</code></td></tr>
        <tr><th>Inventory</th><td>${info.inventory.length ? info.inventory.map((e) => html`<code>${e}</code> `) : '—'} in <code>${info.user_config}</code></td></tr>
        <tr><th>Workspaces folder</th><td><code>${info.workspaces_dir || '—'}</code></td></tr>
        <tr><th>Setup</th><td>${info.setup ? html`<code>${info.setup}</code>` : '—'}</td></tr>
        ${info.unreadable && html`<tr><th>Unreadable</th><td class="state" data-testid="project-unreadable">${info.unreadable}</td></tr>`}
        ${icon && html`<tr><th>Icon</th><td data-testid="project-icon">
          ${['color', 'text', 'image'].map((k) => html`<div key=${k}>${k} ${icon.settings[k] === null ? (k === 'image' ? 'none' : 'default') : html`<code>${String(icon.settings[k])}</code>`}</div>`)}
          ${icon.icon.problem && html`<div class="state">${icon.icon.problem}</div>`}
          <div class="hint">Set it with <code>dk project icon ${info.name}${machineOf(path) ? `@${machineOf(path)}` : ''} --color … --text … --image …</code></div></td></tr>`}
        <tr><th>Default harness</th><td data-testid="project-harness">${hs.default}</td></tr>
      </table>
      <h3>Harnesses</h3>
      <table class="list">
        <tr><th>Name</th><th>From</th><th>Launcher</th></tr>
        ${hs.harnesses.map((h) => html`<tr key=${h.name} class=${h.default ? 'default' : ''}>
          <td>${h.name}${h.default ? ' (default)' : ''}</td>
          <td title=${h.file || ''}>${h.source}</td>
          <td>${h.acp ? html`<code>${h.acp.join(' ')}</code>` : html`<span class="state">${h.error}</span>`}</td></tr>`)}
      </table>
      <h3>Repositories <button class="mini" disabled=${!up} onClick=${() => setAddRepo(!addRepo)} data-testid="add-repo-button">Add repository</button></h3>
      ${addRepo && html`<${AddRepository} project=${path} up=${up} done=${() => { setAddRepo(false); load(); }} />`}
      <table class="list">
        <tr><th>Name</th><th>Clone</th><th>Remote</th><th>Checkout</th><th>Base</th><th>Forge</th></tr>
        ${info.repos.map((r) => html`<tr key=${r.name} data-testid=${`repo-${r.name}`}>
          <td>${r.name}</td>
          <td><code>${r.path}</code>${r.cloned ? '' : html` <span class="state">(not cloned)</span>
            ${r.url && html`<button class="mini" disabled=${!up || !!cloning} onClick=${() => clone(r.name)} data-testid=${`clone-${r.name}`}>${cloning === r.name ? 'Cloning…' : 'Clone'}</button>`}`}</td>
          <td><code>${r.remote || r.url || '—'}</code></td><td><code>${r.checkout}</code></td>
          <td>${r.base || 'default branch'}</td><td>${r.forge || '—'}</td></tr>`)}
      </table>
      <h3>docket.toml</h3>
      <pre>${info.config_text}</pre>
    </div>`;
}

// As the core tells a URL from a path (src/project.rs, `is_url`): the page has no folder a path could start from.
const isUrl = (s) => s.includes('://') || /^[^/:]*@[^/:]*:/.test(s);

function AddRepository({ project, up, done }) {
  const [url, setUrl] = useState('');
  const [name, setName] = useState('');
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async (e) => {
    e.preventDefault();
    if (!isUrl(url.trim())) { setErr('Not a URL. A clone you already have is added with dk repo add <path>.'); return; }
    setBusy(true); setErr('');
    const req = { op: 'repo_add', project, sources: [url.trim()] };
    if (name.trim()) req.name = name.trim();
    const r = await op(req);
    setBusy(false);
    // A repository that was not added is an `exit` of 1, with the reason as the data.
    if (r.ok && !r.exit) done(); else setErr(r.ok ? r.data : r.error);
  };
  return html`
    <form class="inline" onSubmit=${submit} data-testid="add-repo">
      <input placeholder="URL" value=${url} onInput=${(e) => setUrl(e.target.value)} data-testid="repo-url" />
      <input placeholder="Name (optional)" value=${name} onInput=${(e) => setName(e.target.value)} data-testid="repo-name" />
      <button class="primary" disabled=${!up || busy || !url.trim()}>${busy ? 'Cloning…' : 'Add repository'}</button>
      ${err && html`<div class="state">${err}</div>`}
    </form>`;
}

// ---------- workspace details ----------

function WorkspaceView({ project, slug, up, visible, active, open, close }) {
  const snap = useContext(Snap);
  const p = findProject(snap, project);
  const w = p?.workspaces.find((x) => x.slug === slug);
  const [info, setInfo] = useState(null);
  const [err, setErr] = useState('');
  const [adding, setAdding] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [rmErr, setRmErr] = useState('');
  const load = async () => {
    const r = await op({ op: 'ws_show', slug, project });
    if (r.ok) { setInfo(r.data); setErr(''); } else setErr(r.error);
  };
  // Read again when the tab is shown and when the workspace changed.
  const changed = JSON.stringify([w?.state, w?.repos]);
  useEffect(() => { if (visible && up) load(); }, [project, slug, visible, up, changed]);

  const remove = async () => {
    const sessions = w?.sessions || [];
    const names = sessions.map((s) => (s.activity === 'idle' ? s.handle : `${s.handle} (${s.activity})`)).join(', ');
    const theirs = !!w?.other;
    if (!await ask(`Delete workspace ${slug}${theirs ? `, which is ${w.other}’s` : ''}?\n\n${names ? `Its sessions end: ${names}.` : 'It has no sessions.'}\n`
      + 'Unpushed and uncommitted work in it is lost.', 'Delete workspace')) return;
    const tabs = [wsKey(project, slug), ...sessions.map((s) => s.id), ...(w?.terminals || []).map((t) => `term:${t.id}`)];
    setDeleting(true); setRmErr('');
    const r = await op({ op: 'ws_rm', slug, project, theirs });
    setDeleting(false);
    if (r.ok) close(...tabs); else { setRmErr(r.error); load(); }
  };

  const rec = info?.record;
  const state = w?.state || rec?.state;
  return html`
    <div class="details" data-testid="workspace-view">
      <h2>${p && html`<${Icon} owner=${projectOwner(p)} size=${40} />`} ${slug} <${Machine} name=${machineOf(project)} />
        ${startsIn(state) && html`<button class="mini" disabled=${!up || deleting} onClick=${() => setAdding(!adding)} data-testid="ws-add-button">Add repositories</button>`}
        <button class="mini danger" disabled=${!up || deleting} onClick=${remove} data-testid="ws-delete">${deleting ? 'Deleting…' : 'Delete workspace'}</button></h2>
      ${rmErr && html`<div class="state error" data-testid="ws-delete-error">${rmErr}</div>`}
      ${adding && html`<${AddRepositories} project=${project} slug=${slug} has=${Object.keys(rec?.repos || {})} up=${up}
          done=${() => { setAdding(false); load(); }} />`}
      ${err && html`<div class="state error" data-testid="ws-error">${err}</div>`}
      ${!info && !err && html`<div class="meta">${up ? 'Loading…' : 'Not connected.'}</div>`}
      ${rec && !err && html`
        <table>
          <tr><th>Title</th><td>${rec.title}</td></tr>
          <tr><th>State</th><td data-testid="ws-view-state" title=${WS_STATE_TITLE[state] || ''}>${(state || '').replace('_', ' ')}</td></tr>
          <tr><th>Folder</th><td><code>${info.dir}</code></td></tr>
          <tr><th>Created by</th><td><${By} who=${here(rec.created_by, machineOf(project))} />${w?.other && ` for ${w.other}`} on ${new Date(rec.created).toLocaleString()}</td></tr>
        </table>
        <h3>Repositories</h3>
        <table class="list">
          <tr><th>Name</th><th>Checkout</th><th>Branch</th><th>Base</th></tr>
          ${Object.entries(rec.repos || {}).map(([n, r]) => html`<tr key=${n} data-testid=${`ws-repo-${n}`}>
            <td>${n}</td><td><code>${r.checkout}</code></td><td><code>${r.branch || '—'}</code></td><td>${r.base ? html`<code>${r.base}</code>` : '—'}</td></tr>`)}
        </table>`}
      ${w && html`<h3>Sessions</h3>
        ${w.sessions.length === 0 && html`<div class="hint">None.</div>`}
        ${w.sessions.map((s) => html`<${SessionRow} s=${s} cls="" active=${active} open=${open} close=${close} up=${up} key=${s.id} />`)}`}
      ${rec && !err && info.setup_log?.length > 0 && html`<h3>End of setup.log</h3>
        <pre data-testid="setup-log">${info.setup_log.join('\n')}</pre>`}
    </div>`;
}

function AddRepositories({ project, slug, has, up, done }) {
  const [repos, setRepos] = useState(null); // the project's cloned repositories
  const [picked, setPicked] = useState({}); // repository -> its existing branch, '' for a new one
  const [out, setOut] = useState('');
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    op({ op: 'project_show', project }).then((r) => {
      if (!r.ok || r.data.unreadable) setErr(r.ok ? r.data.unreadable : r.error);
      else setRepos(r.data.repos.filter((x) => x.cloned).map((x) => x.name));
    });
  }, [project]);
  const toggle = (n) => setPicked(({ [n]: was, ...rest }) => (was === undefined ? { ...rest, [n]: '' } : rest));
  const submit = async (e) => {
    e.preventDefault();
    setBusy(true); setErr('');
    const list = chosen.map((repo) => (picked[repo].trim() ? { repo, branch: picked[repo].trim() } : { repo }));
    const r = await streamResult({ op: 'ws_add', project, slug, repos: list }, setOut);
    setBusy(false); setOut('');
    if (r.ok) done(); else setErr(r.error);
  };
  // While it runs, the ones being added are in the workspace already.
  const free = (repos || []).filter((n) => !has.includes(n) || (busy && n in picked));
  const chosen = Object.keys(picked).filter((n) => free.includes(n));
  return html`
    <form class="inline" onSubmit=${submit} data-testid="add-repos">
      ${repos && free.length === 0 && html`<div class="hint">Every cloned repository of the project is in this workspace.</div>`}
      ${free.map((n) => html`
        <div class="pick" key=${n}><label class="check"><input type="checkbox" disabled=${busy} checked=${n in picked} onChange=${() => toggle(n)} /> ${n}</label>
          ${n in picked && html`<input placeholder=${`Existing branch (optional; else a new branch ${slug})`} value=${picked[n]} disabled=${busy}
              onInput=${(e) => setPicked({ ...picked, [n]: e.target.value })} data-testid=${`branch-${n}`} />`}</div>`)}
      <button class="primary" disabled=${!up || busy || chosen.length === 0}>${busy ? 'Adding and setting up…' : 'Add'}</button>
      ${out && html`<div class="hint">${out}</div>`}
      ${err && html`<div class="state">${err}</div>`}
    </form>`;
}

// ---------- needs you ----------

function Needs({ needs, notices, open, dismiss, off, gone, forget }) {
  const snap = useContext(Snap);
  const ownerOf = (space, m) => {
    const bot = space?.kind === 'bot' && findBot(snap, m ? `${space.name}@${m}` : space.name);
    const project = space && space.kind !== 'bot' && findProject(snap, onMachine(space.kind === 'project' ? space.dir : space.project, m));
    return bot ? botOwner(bot) : project ? projectOwner(project) : null;
  };
  // In the app only: what its notifications have to say here (docs/specs/app.md).
  const lines = html`
    ${off && html`<div class="needs-line" data-testid="notifications-off">Notifications are off.
      <a class="start" href=${appLink('notifications')}>Open notification settings</a></div>`}
    ${gone && html`<div class="needs-line" data-testid="session-gone">The session of that notification is gone.
      <button class="mini" onClick=${forget}>Dismiss</button></div>`}`;
  const list = (mine) => html`<div class="needs-list">
      ${needs.filter((s) => !s.waitsFor === mine).map((s) => html`
        <div class=${`entry ${s.away ? 'away' : ''}`} onClick=${() => !s.away && open(s.id)} key=${s.id} data-testid="needs-entry">
          <${Icon} owner=${s.owner} size=${28} />
          <div class="body"><div class="where"><${Machine} name=${s.machine} /> ${s.title} · ${s.harness}${s.started_by?.startsWith('bot:') ? ` · started by ${s.started_by}` : ''}${s.waitsFor ? ` · for ${s.waitsFor}` : ''}</div>
          <div class="what">${requestSummary(s.request)}</div></div>
        </div>`)}
      ${notices.filter((n) => !n.waitsFor === mine).map((n) => html`
        <div class="entry" key=${n.key} data-key=${n.key} tabindex="-1" data-testid="notice">
          <${Icon} owner=${ownerOf(n.space, n.machine)} size=${28} />
          <div class="body"><div class="where"><${Machine} name=${n.machine} /> ${n.from ? called(snap, n.from) : 'notify'}${n.space ? ` · ${n.space.name}` : ''}${n.waitsFor ? ` · for ${n.waitsFor}` : ''} · ${new Date(n.time).toLocaleTimeString()}</div>
          <div class="what">${n.text}</div></div>
          <button class="mini" onClick=${() => dismiss(n)}>Dismiss</button>
        </div>`)}
    </div>`;
  const others = [...needs, ...notices].filter((x) => x.waitsFor).length;
  return html`
    ${lines}
    ${needs.length + notices.length > others ? list(true) : html`<div class="empty">Nothing needs you.</div>`}
    ${others > 0 && html`<details class="for-others" data-testid="for-others"><summary>For others (${others})</summary>${list(false)}</details>`}`;
}

// ---------- groups (docs/specs/groups.md, "The page") ----------

// The last entry I have seen of each group, by its key. With when it was made, since a new one can have an old one's name.
const seenKey = 'dk-groups-seen';
function groupsSeen() {
  try { return JSON.parse(localStorage.getItem(seenKey) || '{}') || {}; } catch { return {}; }
}
const isNew = (g) => !!g.last && groupsSeen()[g.key] !== `${g.created} ${g.last.n}`;
function markSeen(g) {
  if (g.last && isNew(g)) localStorage.setItem(seenKey, JSON.stringify({ ...groupsSeen(), [g.key]: `${g.created} ${g.last.n}` }));
}

function GroupRow({ g, active, open }) {
  const snap = useContext(Snap);
  // What I wrote myself is not news, and what is open is seen.
  const news = active !== g.key && isNew(g) && !isMe(snap, here(g.last.from, g.machine));
  return html`
    <div class=${`row l1 ${active === g.key ? 'active' : ''}`} onClick=${() => open(g.key)} data-testid=${`group-${g.name}`}
        title=${g.error || g.members.map((m) => m.name).join(', ')}>
      <${Activity} activity=${busiest(g.members)} />
      <span class="name">${g.name}</span>
      ${g.error && html`<span class="meta">unreadable</span>`}
      ${g.other && html`<span class="meta" data-testid="for">${g.other}</span>`}
      ${news && html`<span class="news" role="img" aria-label="new messages" data-testid="group-news"></span>`}
    </div>`;
}

function NewGroup({ on, bots, up, done }) {
  const [name, setName] = useState('');
  const [picked, setPicked] = useState([]);
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async (e) => {
    e.preventDefault();
    setBusy(true); setErr('');
    const r = await op({ op: 'group_new', on, name: name.trim(), members: picked });
    setBusy(false);
    if (r.ok) done(name.trim()); else setErr(r.error);
  };
  return html`
    <form onSubmit=${submit} data-testid="new-group">
      <input placeholder="Name" aria-label="Name" value=${name} onInput=${(e) => setName(e.target.value)} data-testid="group-name" />
      ${bots.filter((b) => b.status === 'ok').map((b) => html`<label class="check" key=${b.name}>
        <input type="checkbox" checked=${picked.includes(b.name)}
          onChange=${(e) => setPicked(e.target.checked ? [...picked, b.name] : picked.filter((x) => x !== b.name))} />
        <${Icon} owner=${botOwner(b)} size=${16} /> ${b.name}</label>`)}
      <button class="primary" disabled=${!up || busy || !name.trim() || !picked.length}>Create group</button>
      ${err && html`<div class="state">${err}</div>`}
    </form>`;
}

const listed = (names) => (names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`);
const DOES = { working: 'working', waiting: 'waiting for an answer' };

// What a member is doing; a click opens its session for the group.
function Member({ g, m, up, open, act }) {
  const snap = useContext(Snap);
  const bot = findBot(snap, g.machine ? `${m.name}@${g.machine}` : m.name);
  const does = m.unavailable ? 'unavailable' : m.state === 'error' ? 'failed' : DOES[m.activity] || '';
  const drop = async () => {
    if (await ask(`Take ${m.name} out of ${g.name}? Its session for the group ends.`, 'Take out')) act('group_drop', { members: [m.name] });
  };
  return html`<span class="member" data-testid=${`member-${m.name}`}>
    <button class="who" disabled=${!m.session} onClick=${() => open(m.session)}
        title=${m.unavailable || (m.session ? `Open ${m.name}’s session for this group` : `${m.name} was not mentioned yet`)}>
      <${Icon} owner=${bot && botOwner(bot)} size=${18} /> ${m.name} <${Activity} activity=${m.activity} />
      ${does && html`<span class=${does === 'failed' || does === 'unavailable' ? 'state' : 'meta'}>${does}</span>`}</button>
    <button class="x" disabled=${!up} title=${`Take ${m.name} out`} aria-label=${`Take ${m.name} out`} onClick=${drop}>×</button>
  </span>`;
}

// One entry. A bot writes Markdown; what a person wrote is shown as it is.
function GroupEntry({ e, g }) {
  const snap = useContext(Snap);
  const from = here(e.from, g.machine);
  const bot = e.from.startsWith('bot:') && findBot(snap, from.slice(4));
  const mine = isMe(snap, from);
  return html`<div class=${`said ${mine ? 'mine' : ''}`} data-testid="group-entry">
    <div class="from">${bot && html`<${Icon} owner=${botOwner(bot)} size=${22} />`}
      <b>${e.from.startsWith('bot:') ? e.from.slice(4) : called(snap, from)}</b>
      <span class="meta" title=${`#${e.n}`}>${clock(e.time)}</span></div>
    ${bot || e.from.startsWith('bot:') ? html`<${Markdown} text=${e.text} />` : html`<div class="text">${e.text}</div>`}
    ${e.wakes?.length > 0 && html`<div class="meta" data-testid="entry-woke">woke ${listed(e.wakes)}</div>`}
  </div>`;
}

function GroupView({ id, group, aim, up, away, visible, open, close }) {
  const snap = useContext(Snap);
  const [entries, setEntries] = useState([]);
  const [text, setText] = useState('');
  const [caret, setCaret] = useState(0);
  const [pick, setPick] = useState(0);
  const [menuOff, setMenuOff] = useState(false);
  const [whom, setWhom] = useState(null); // what the core says of the text in the box: {wakes, tells, notes}
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const box = useRef(null);
  const scroller = useRef(null);
  const last = useRef(null); // the group before it was deleted
  if (group) last.current = group;
  const g = group || last.current;
  const name = plain(id).slice(6);
  const on = machineOf(id);
  const ask1 = (what, more = {}) => op({ op: what, on, name, ...more });

  // What is new since the last entry here; all of it when the group is another one of the same name.
  const have = useRef({ created: null, n: 0 });
  const n = group?.last?.n || 0;
  useEffect(() => {
    if (!group || !up) return undefined;
    let alive = true;
    const fresh = have.current.created !== group.created;
    if (!fresh && have.current.n >= n) return undefined;
    (async () => {
      const r = await ask1('group_read', { since: fresh ? 0 : have.current.n });
      if (!alive) return;
      if (!r.ok) { setErr(r.error); return; }
      have.current = { created: group.created, n: r.data.length ? r.data[r.data.length - 1].n : fresh ? 0 : have.current.n };
      setEntries((old) => (fresh ? r.data : [...old, ...r.data.filter((e) => !old.some((o) => o.n === e.n))]));
    })();
    return () => { alive = false; };
  }, [group?.created, n, up]);

  const shown = useRef(0);
  useEffect(() => {
    const el = scroller.current;
    if (!el || !visible) return;
    // To the end at first, and then only when I was there.
    if (!shown.current || el.scrollHeight - el.scrollTop - el.clientHeight < 400) el.scrollTop = el.scrollHeight;
    shown.current = entries.length;
  }, [entries, visible]);
  useEffect(() => { if (visible && group) markSeen(group); });

  useEffect(() => {
    if (!aim) return;
    (box.current && !box.current.disabled ? box.current : scroller.current)?.focus();
  }, [aim]);

  // Whom it wakes, only the core says, so that the page and it cannot differ.
  const members = (group?.members || []).map((m) => m.name).join(' ');
  useEffect(() => {
    if (!up || !group || group.closed) { setWhom(null); return undefined; }
    if (!text.includes('@')) { setWhom({ wakes: [], tells: [], notes: [] }); return undefined; }
    let alive = true;
    const t = setTimeout(async () => {
      const r = await ask1('group_wakes', { text });
      if (alive) setWhom(r.ok ? r.data : null);
    }, 80);
    return () => { alive = false; clearTimeout(t); };
  }, [text, members, up, group?.closed]);

  const act = async (what, more) => {
    setErr('');
    const r = await ask1(what, more);
    if (!r.ok) setErr(r.error);
    return r.ok;
  };
  const theirs = !!g?.other;
  const whose = theirs ? ` It is ${g.other}’s.` : '';
  const shut = async () => {
    if (await ask(`Close ${name}?${whose} The bots’ sessions for it end. It can be read, and opened again.`, 'Close')) act('group_close', { theirs });
  };
  const remove = async () => {
    if (await ask(`Delete ${name} and everything said in it?${whose}`, 'Delete') && await act('group_rm', { theirs })) close();
  };

  // While the text before the cursor ends in `@` and the start of a name.
  const at = /(^|[\s(])@([A-Za-z0-9._-]*)$/.exec(text.slice(0, caret));
  const people = (snap?.people || []).filter((p) => !p.me && here(p.address, null) === here(`user:${p.name}`, on));
  const names = g ? [...g.members.map((m) => ({ name: m.name, what: 'bot' })), { name: 'all', what: 'every bot' },
    ...people.map((p) => ({ name: p.name, what: p.shown }))] : [];
  const matches = at && !menuOff ? names.filter((x) => x.name.startsWith(at[2].toLowerCase()) && x.name !== at[2]) : [];
  const sel = Math.min(pick, matches.length - 1);
  const complete = (x) => {
    const start = caret - at[2].length;
    const next = `${text.slice(0, start)}${x.name} `;
    setText(next + text.slice(caret).replace(/^ /, ''));
    setCaret(next.length); setPick(0);
    requestAnimationFrame(() => box.current?.setSelectionRange(next.length, next.length));
  };
  const canSend = up && !!group && !group.closed && !busy;
  const send = async () => {
    const said = box.current.value;
    if (!said.trim() || !canSend) return;
    setBusy(true); setErr('');
    const r = await op({ op: 'send', on, to: `group:${name}`, text: said });
    setBusy(false);
    if (!r.ok) { setErr(r.error); return; }
    setErr(r.data.notes.join('\n'));
    // What I typed while it was sent stays.
    setText((t) => (t === said ? '' : t));
  };
  const onKey = (e) => {
    if (e.isComposing) return;
    if (matches.length) {
      const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
      if (by) { e.preventDefault(); setPick((sel + by + matches.length) % matches.length); return; }
      if (e.key === 'Escape') { e.preventDefault(); setMenuOff(true); return; }
      if (e.key === 'Tab' || (e.key === 'Enter' && !e.shiftKey)) { e.preventDefault(); complete(matches[sel]); return; }
    }
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); }
  };
  const where = (e) => setCaret(e.target.selectionStart);

  if (!g) return html`<div class="empty">${snap ? `There is no group ${name}.` : ''}</div>`;
  if (g.error) return html`<div class="empty state">${g.error}</div>`;
  const others = (snap?.bots || []).filter((b) => b.status === 'ok' && (b.machine || null) === on && !g.members.some((m) => m.name === b.name));
  const note = away ? `${away.name} is away${away.reason ? `: ${away.reason}` : ''}`
    : !group ? 'This group was deleted.' : group.closed ? 'This group is closed. What was said stays.' : '';
  const says = whom && [
    `wakes ${listed(whom.wakes) || 'nobody'}`, whom.tells.length && `tells ${listed(whom.tells)}`, ...(matches.length ? [] : whom.notes)].filter(Boolean).join(' · ');
  return html`
    <div class="chat-head group-head" data-testid="group-header">
      <span class="title">${name}</span><${Machine} name=${on} />
      <span class="members">${g.members.map((m) => html`<${Member} g=${g} m=${m} up=${up && !!group} open=${open} act=${act} key=${m.name} />`)}
        ${others.length > 0 && html`<select value="" disabled=${!up || !group} aria-label="Add a bot" data-testid="group-add"
          onChange=${(e) => { const b = e.target.value; e.target.value = ''; if (b) act('group_add', { members: [b] }); }}>
          <option value="">Add…</option>${others.map((b) => html`<option value=${b.name} key=${b.name}>${b.name}</option>`)}</select>`}</span>
      ${group && html`<span class="acts">
        ${g.closed ? html`<button class="mini" disabled=${!up} onClick=${() => act('group_reopen')}>Reopen</button>`
          : html`<button class="mini" disabled=${!up} onClick=${shut}>Close</button>`}
        <button class="mini danger" disabled=${!up} onClick=${remove}>Delete</button></span>`}
    </div>
    <div class="chat" ref=${scroller} tabindex="-1" data-testid="group-chat">
      ${entries.length === 0 && html`<div class="msg note">Nothing said yet. Write @ and a bot’s name to wake it.</div>`}
      ${entries.map((e) => html`<${GroupEntry} e=${e} g=${g} key=${`${have.current.created} ${e.n}`} />`)}
    </div>
    <div class="compose">
      ${note && html`<div class="info" data-testid="group-note">${note}</div>`}
      ${err && html`<div class="state" data-testid="group-error">${err}</div>`}
      ${matches.length > 0 && html`<div class="commands" data-testid="mentions">${matches.map((x, i) => html`
        <div class=${`cmd${i === sel ? ' on' : ''}`} key=${x.name} data-testid="mention"
          onMouseDown=${(e) => { e.preventDefault(); complete(x); }}><b>@${x.name}</b> <span>${x.what}</span></div>`)}</div>`}
      <div class="box">
        <textarea ref=${box} data-testid="group-prompt" aria-label="Message" placeholder=${canSend || busy ? 'Message, with @ for who should answer' : ''} value=${text}
          disabled=${!group || group.closed}
          onInput=${(e) => { setText(e.target.value); where(e); setMenuOff(false); setPick(0); }}
          onKeyUp=${where} onClick=${where} onKeyDown=${onKey}></textarea>
        <button class="primary" disabled=${!canSend || !text.trim()} onClick=${send} data-testid="group-send">Send</button>
      </div>
      <div class="info" aria-live="polite" data-testid="group-wakes">${says || ''}</div>
    </div>`;
}

// ---------- the office (docs/specs/office.md) ----------

// Everything in the office that can be clicked, with a label that says what the picture shows.
function officeThings(snap) {
  const list = [];
  const now = (s) => (s.state === 'active' ? s.activity : s.state.replace('_', ' '));
  const person = (s, where) => list.push({ kind: 'person', id: s.id, label: `Session ${s.handle} in ${where}: ${now(s)}` });
  for (const b of snap.bots) {
    const sessions = b.sessions || [];
    if (!sessions.some((s) => s.main)) list.push({ kind: 'bot', id: `bot:${b.name || b.path}`, label: `Bot ${b.name || b.path}: ${b.status === 'ok' ? 'switched off' : b.status}` });
    for (const s of sessions) person(s, `bot ${b.name}`);
  }
  for (const p of snap.projects) {
    list.push({ kind: 'room', id: `project:${p.path}`, label: `Project ${p.name}${p.available ? '' : ': closed'}` });
    for (const s of p.sessions || []) person(s, `the folder of ${p.name}`);
    for (const w of p.workspaces) {
      list.push({ kind: 'table', id: wsKey(p.path, w.slug), label: `Workspace ${w.slug} in ${p.name}: ${w.state.replace('_', ' ')}` });
      for (const s of w.sessions) person(s, `${p.name} / ${w.slug}`);
    }
  }
  return list;
}

function OfficeView({ snap, sessions, needs, notice, up, visible, open }) {
  const canvas = useRef(null);
  const office = useRef(null);
  const turn = useRef(0);
  const heard = useRef(notice?.key);
  const [picked, setPicked] = useState(null); // {kind, id}: what the dialogue is about
  const [legend, setLegend] = useState(false);

  // Layout effects, so the office and its keys are ready as soon as the tab is drawn.
  useLayoutEffect(() => {
    office.current = createOffice(canvas.current, {
      onPick: setPicked, textOn, iconUrl,
    });
    canvas.current.office = office.current; // for the tests
    return () => office.current.stop();
  }, []);
  useLayoutEffect(() => { if (snap) office.current.update(snap); }, [snap]);
  useLayoutEffect(() => office.current.run(visible), [visible]);
  useLayoutEffect(() => office.current.select(picked), [picked]);
  useEffect(() => {
    if (!notice || notice.key === heard.current) return;
    heard.current = notice.key;
    if (notice.session && notice.text) office.current.say(notice.session, String(notice.text));
  }, [notice]);

  const things = useMemo(() => (snap ? officeThings(snap) : []), [snap]);
  // The dialogue closes with what it is about.
  const gone = picked && !things.some((t) => t.kind === picked.kind && t.id === picked.id)
    && !(picked.kind === 'table' && picked.id.startsWith('project:') && findProject(snap, picked.id.slice(8))?.sessions?.length);
  useEffect(() => { if (gone) setPicked(null); }, [gone]);

  const nextNeed = () => {
    if (!needs.length) return;
    const { id } = needs[turn.current++ % needs.length];
    office.current.show(id);
    setPicked({ kind: 'person', id });
  };
  const onNext = useRef(null); // set while rendering, so a key never acts on an earlier snapshot
  onNext.current = nextNeed;
  useLayoutEffect(() => {
    if (!visible) return undefined;
    const key = (e) => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.target.closest?.('input, textarea, select')) return;
      if (e.key === 'Escape') setPicked(null);
      else if (e.key === '0') office.current.fit();
      else if (e.key === 'n') onNext.current();
    };
    addEventListener('keydown', key);
    return () => removeEventListener('keydown', key);
  }, [visible]);

  const all = Object.values(sessions);
  const n = (k, one) => `${k} ${one}${k === 1 ? '' : 's'}`;
  const tables = (snap?.projects || []).reduce((k, p) => k + p.workspaces.length, 0);
  const counts = snap ? `${n(snap.bots.length, 'bot')} · ${n(snap.projects.length, 'room')} · ${n(tables, 'table')} · ${all.filter((s) => s.activity === 'working').length} of ${all.length} working` : 'opening…';

  return html`<div class="office" data-testid="office">
    <canvas ref=${canvas} aria-hidden="true"></canvas>
    <div class="things">${things.map((t) => html`<button key=${`${t.kind} ${t.id}`} data-testid=${`office-${t.kind}-${t.id}`}
        onClick=${() => { if (t.kind === 'person') office.current.show(t.id); setPicked({ kind: t.kind, id: t.id }); }}>${t.label}</button>`)}</div>
    <div class="box bar"><b>DOCKET INC.</b><span data-testid="office-counts">${counts}</span>
      ${needs.length > 0 && html`<button class="need" onClick=${nextNeed} data-testid="office-needs">! ${needs.length} need${needs.length === 1 ? 's' : ''} you</button>`}
      <button class="bare" title="Legend" aria-expanded=${legend} onClick=${() => setLegend(!legend)}>?</button></div>
    ${legend && html`<div class="box legend">
      <p><b>Robots</b> are bots, small ones their other sessions. A grey robot has no main session.</p>
      <p><b>Rooms</b> are projects, <b>tables</b> workspaces, <b>people</b> sessions. The dark counter is the project's own folder.</p>
      <p><b>Shirts</b>: the colour of the bot that started the session; white is mine.</p>
      <p><b>Bubbles</b>: … working, yellow ! waits on me, white ! waits on someone else, Z interrupted, X failed, ${'>_'} in its TUI.</p>
      <p><b>On a table</b>: papers are PRs, boxes mean it is being set up, a red flag that setup failed.</p>
      <p>Drag to pan, scroll to zoom, 0 to fit, N for who needs me.</p></div>`}
    ${picked && !gone && html`<${OfficeTalk} key=${`${picked.kind} ${picked.id}`} picked=${picked} snap=${snap} info=${sessions[picked.id]} up=${up}
        open=${open} close=${() => setPicked(null)} />`}
  </div>`;
}

function OfficeTalk({ picked, snap, info, up, open, close }) {
  const box = (title, facts, more, button) => html`<div class="box talk" data-testid="office-talk">
    <div class="body"><h2>${title}</h2><div class="facts">${facts.filter(Boolean).join(' · ')}</div>${more}</div>
    <div class="side-acts">${button}<button class="bare" title="Close" onClick=${close}>×</button></div>
  </div>`;
  const go = (key, label) => html`<button onClick=${() => open(key)} data-testid="office-open">${label}</button>`;
  if (picked.kind === 'person') {
    if (!info) return null;
    return box(info.where.join(' › '),
      [info.state === 'active' ? info.activity : info.state.replace('_', ' '), info.harness, modelName(info.model), `started by ${calledFor(snap, info.started_by, info)}`],
      html`<${OfficeWords} info=${info} up=${up} />`, go(info.id, 'Open chat'));
  }
  if (picked.kind === 'bot') {
    const b = snap.bots.find((x) => `bot:${x.name || x.path}` === picked.id);
    return b && box(b.name || b.path, [b.status === 'ok' ? `no main session: start it in the sidebar or with dk bot start ${b.name}` : b.status, b.path]);
  }
  if (picked.kind === 'room' || picked.id.startsWith('project:')) {
    const p = findProject(snap, picked.id.slice(8));
    return p && box(p.name, [picked.kind === 'table' && 'sessions in the project folder', !p.available && 'unavailable', p.path], null, go(picked.id, 'Open project'));
  }
  const { project, slug } = wsOf(picked.id);
  const p = findProject(snap, project);
  const w = p?.workspaces.find((x) => x.slug === slug);
  return w && box(`${p.name} › ${slug}`,
    [w.title !== slug && w.title, w.state.replace('_', ' '), `created by ${calledFor(snap, w.created_by, w)}`, `${w.sessions.length} at the table`, Object.keys(w.repos || {}).join(', ')],
    null, go(picked.id, 'Open workspace'));
}

// What a session said in its last turn, and its open request with the chat's card.
function OfficeWords({ info, up }) {
  const [said, setSaid] = useState(null);
  const [card, setCard] = useState(null);
  const r = info.request;
  useEffect(() => {
    let alive = true;
    op({ op: 'session_read', id: info.id }).then((x) => {
      if (!alive) return;
      let t = x.ok ? String(x.data || '') : x.error;
      // The core ends the text with the open request, which the card shows.
      const at = x.ok && r ? t.lastIndexOf(`${r.method === 'session/request_permission' ? `Permission: ${r.params?.toolCall?.title || 'a tool call'}` : `Question: ${r.params?.message || ''}`}\n`) : -1;
      if (at >= 0) t = t.slice(0, at);
      setSaid(t.trim() || (r ? '' : 'Has not said anything yet.'));
    });
    return () => { alive = false; };
  }, [info.id, info.activity, r?.rid]);
  useEffect(() => {
    // An answered card and one with an error stay until the next request; an open one goes with its request.
    if (r) setCard((c) => (c && c.rid === r.rid ? c : { rid: r.rid, method: r.method, params: r.params, status: 'open' }));
    else setCard((c) => (c && c.status === 'open' && !c.sending && !c.err ? null : c));
  }, [r?.rid, card?.sending]);
  return html`${said && html`<div class="say" data-testid="office-said">${said}</div>`}
    ${card && html`<${RequestCard} key=${card.rid} it=${card} tool=${card.params?.toolCall} sessionId=${info.id} up=${up} patch=${(f) => setCard((c) => c && f(c))} />`}`;
}

// ---------- chat ----------

let nextPid = 1;

// An ACP tool call with a tool_call, tool_call_update or a permission request's toolCall over it: a field that is
// present replaces the old one. The chat keeps the tool call as its item's `tool`, apart from the item's own fields,
// so ACP's fields (its `kind` among them) never overwrite the chat's.
function mergeTool(tool, u) {
  const out = { ...tool };
  for (const [k, v] of Object.entries(u)) {
    if (k !== 'sessionUpdate' && v !== undefined && v !== null) out[k] = v;
  }
  return out;
}

// What a turn's stop reason says, or nothing for an ordinary end.
const STOP_REASONS = {
  cancelled: 'Turn cancelled.',
  max_tokens: 'Turn stopped: the agent reached its token limit.',
  max_turn_requests: 'Turn stopped: the agent reached its limit of requests in one turn.',
  refusal: 'The agent refused to continue.',
};
const stopNote = (reason) => (!reason || reason === 'end_turn' ? '' : STOP_REASONS[reason] || `Turn stopped: ${reason}.`);

// A line diff of two texts, as [kind, line] with kind ' ', '-' or '+'.
function diffLines(oldText, newText) {
  const a = oldText ? oldText.replace(/\n$/, '').split('\n') : [];
  const b = newText ? newText.replace(/\n$/, '').split('\n') : [];
  let pre = 0;
  while (pre < a.length && pre < b.length && a[pre] === b[pre]) pre++;
  let suf = 0;
  while (suf < a.length - pre && suf < b.length - pre && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf++;
  const x = a.slice(pre, a.length - suf);
  const y = b.slice(pre, b.length - suf);
  let mid;
  if (x.length * y.length > 4_000_000) {
    mid = [...x.map((l) => ['-', l]), ...y.map((l) => ['+', l])];
  } else {
    // The longest common subsequence, then a walk along it.
    const n = x.length, m = y.length;
    const L = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
    for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) {
      L[i][j] = x[i] === y[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1]);
    }
    mid = [];
    let i = 0, j = 0;
    while (i < n || j < m) {
      if (i < n && j < m && x[i] === y[j]) { mid.push([' ', x[i]]); i++; j++; }
      else if (i < n && (j === m || L[i + 1][j] >= L[i][j + 1])) { mid.push(['-', x[i]]); i++; }
      else { mid.push(['+', y[j]]); j++; }
    }
  }
  return [...a.slice(0, pre).map((l) => [' ', l]), ...mid, ...a.slice(a.length - suf).map((l) => [' ', l])];
}

// A run of unchanged lines longer than CONTEXT on each side of a change is folded to one line.
const CONTEXT = 3;
function foldContext(lines) {
  const out = [];
  let i = 0;
  while (i < lines.length) {
    if (lines[i][0] !== ' ') { out.push(lines[i++]); continue; }
    let j = i;
    while (j < lines.length && lines[j][0] === ' ') j++;
    const head = i === 0 ? 0 : CONTEXT;
    const tail = j === lines.length ? 0 : CONTEXT;
    if (j - i > head + tail + 1) {
      out.push(...lines.slice(i, i + head), ['…', `${j - i - head - tail} unchanged lines`], ...lines.slice(j - tail, j));
    } else out.push(...lines.slice(i, j));
    i = j;
  }
  return out;
}

function Diff({ d }) {
  const lines = foldContext(diffLines(d.oldText, d.newText));
  return html`<div class="diff" data-testid="diff">
    <div class="path">${d.oldText == null ? 'new file ' : ''}${d.path}</div>
    <pre>${lines.map(([k, l]) => html`<div class=${k === '+' ? 'add' : k === '-' ? 'del' : k === '…' ? 'fold' : ''}>${k === '…' ? `⋯ ${l}` : `${k} ${l}`}</div>`)}</pre>
  </div>`;
}

const hasInput = (t) => t.rawInput !== undefined && !(typeof t.rawInput === 'object' && t.rawInput && !Object.keys(t.rawInput).length);
const hasDetails = (t) => (t.content && t.content.length) || (t.locations && t.locations.length) || hasInput(t);

// A tool call's locations, its content and, when it has no content, its raw input.
function ToolDetails({ t }) {
  return html`<div class="tool-details" data-testid="tool-details">
    ${(t.locations || []).length > 0 && html`<div class="locs">${t.locations.map((l) => html`<code>${l.path}${l.line ? `:${l.line}` : ''}</code> `)}</div>`}
    ${(t.content || []).map((c) => (c.type === 'diff'
    ? html`<${Diff} d=${c} />`
    : c.type === 'terminal'
      ? html`<div class="note">Terminal ${c.terminalId} (not shown)</div>`
      : html`<pre class="out">${c.content?.type === 'text' ? c.content.text : `[${c.content?.type || c.type}]`}</pre>`))}
    ${!(t.content || []).length && hasInput(t) && html`<pre class="out">${JSON.stringify(t.rawInput, null, 2)}</pre>`}
  </div>`;
}

function changes(t) {
  const n = (t.content || []).filter((c) => c.type === 'diff').length;
  return n ? `${n} ${n === 1 ? 'file' : 'files'}` : '';
}

// A prompt as a chat item. A message (docs/specs/messages.md) says so beside its text: `m` is the line the core sent, with
// `from`, `reply_to` and whether its first line is a `header`; a text that only looks like it has one stays text.
function userItem(text, m) {
  const it = { kind: 'user', text, message: m.message_id, from: m.from, replyTo: m.reply_to };
  return m.header ? { ...it, text: text.slice(text.indexOf('\n') + 1) } : it;
}

// Fold one ACP session/update into the chat's items; `m` is the core's line it came in.
function applyUpdate(items, u, m) {
  const last = items[items.length - 1];
  const text = u.content?.type === 'text' ? u.content.text : u.content ? `[${u.content.type}]` : '';
  switch (u.sessionUpdate) {
    case 'user_message_chunk':
      if (last?.kind === 'user' && last.fromLog && !m.message_id && !last.message && !m.header && last.from === m.from) return [...items.slice(0, -1), { ...last, text: last.text + text }];
      return [...items, { ...userItem(text, m), fromLog: true }];
    case 'agent_message_chunk':
    case 'agent_thought_chunk': {
      const kind = u.sessionUpdate === 'agent_message_chunk' ? 'agent' : 'thought';
      if (last?.kind === kind) return [...items.slice(0, -1), { ...last, text: last.text + text }];
      return [...items, { kind, text }];
    }
    case 'tool_call':
      return [...items, { kind: 'tool', id: u.toolCallId, tool: mergeTool({ title: 'tool call', status: 'pending' }, u) }];
    case 'tool_call_update':
      return items.map((it) => (it.kind === 'tool' && it.id === u.toolCallId ? { ...it, tool: mergeTool(it.tool, u) } : it));
    case 'plan':
      if (last?.kind === 'plan') return [...items.slice(0, -1), { kind: 'plan', entries: u.entries || [] }];
      return [...items, { kind: 'plan', entries: u.entries || [] }];
    default:
      return items;
  }
}

// The chat's items as it draws them: a run of tool calls becomes one block, everything else stays an item. A run
// starts at a tool call and ends at the next item I should read (a message, a request, an error). Thoughts and plans
// inside it do not end it, nor does a message that has no text yet. Its key comes from its first call, not from its
// place, so it stays the same when the chat reattaches and draws the replay.
function toBlocks(items) {
  const blocks = [];
  const seen = {};
  let run = null;
  items.forEach((it, n) => {
    const inRun = it.kind === 'tool' || (run && (it.kind === 'thought' || it.kind === 'plan' || (it.kind === 'agent' && !it.text.trim())));
    if (!inRun) {
      run = null;
      blocks.push({ it, n });
      return;
    }
    if (!run) {
      seen[it.id] = (seen[it.id] || 0) + 1;
      run = { run: [], key: `run-${it.id}-${seen[it.id]}` };
      blocks.push(run);
    }
    run.run.push({ it, n });
  });
  return blocks;
}

const unfinished = (t) => t.status === 'pending' || t.status === 'in_progress';

// Mark the runs the agent is working on, given that a turn is running: those of this turn (no started prompt after
// them) that are the last thing in the chat or have an unfinished call. An open request may follow such a run.
function markLive(blocks) {
  let tail = true;
  for (let i = blocks.length - 1; i >= 0; i--) {
    const b = blocks[i];
    if (b.run) {
      b.live = tail || b.run.some(({ it }) => it.kind === 'tool' && unfinished(it.tool));
      tail = false;
    } else if (b.it.kind === 'user' && !b.it.queued) return;
    else if (b.it.kind !== 'user') tail = false;
  }
}

// A run of tool calls: one line, which expands to the calls. The run's last plan stays in sight below the line.
function ToolRun({ run, live, working, open, onToggle, item }) {
  const calls = run.filter(({ it }) => it.kind === 'tool').map(({ it }) => it.tool);
  const plan = run.findLast(({ it }) => it.kind === 'plan');
  const failed = calls.filter((t) => t.status === 'failed').length;
  const now = live && (calls.findLast(unfinished) || calls[calls.length - 1]);
  const count = `${calls.length} tool ${calls.length === 1 ? 'call' : 'calls'}`;
  return html`<details class="msg run" open=${open} data-testid="tool-run"
      onToggle=${(e) => onToggle(e.currentTarget.open)}>
      <summary data-testid="tool-run-line">
        ${now && html`<${Activity} activity=${working ? 'working' : 'waiting'} /><span class="title">${now.title}</span>`}
        <span class="calls-made">${count}</span>
        ${failed > 0 && html`<span class="failed">${failed} failed</span>`}
      </summary>
      <div class="calls">${run.filter((b) => b !== plan).map(item)}</div>
    </details>
    ${plan && item(plan)}`;
}

function Markdown({ text }) {
  const h = useMemo(() => DOMPurify.sanitize(marked.parse(text || '')), [text]);
  return html`<div class="msg agent" dangerouslySetInnerHTML=${{ __html: h }}></div>`;
}

function Chat({ id, info, aim, up, away, close, doneTick, doneData }) {
  const snap = useContext(Snap);
  const [items, setItems] = useState([]);
  const [commands, setCommands] = useState([]);
  const [pick, setPick] = useState(0);
  const [menuOff, setMenuOff] = useState(false);
  const [state, setState] = useState(null);
  const [conn, setConn] = useState('connecting');
  const [text, setText] = useState('');
  const [fatal, setFatal] = useState('');
  const [openRuns, setOpenRuns] = useState({}); // the runs of tool calls I expanded, by key
  const ws = useRef(null);
  const pending = useRef([]); // our prompts not yet ended, oldest first
  const scroller = useRef(null);

  const patch = (pred, f) => setItems((its) => its.map((it) => (pred(it) ? f(it) : it)));
  const unqueueFirst = () => {
    const first = pending.current[0];
    if (first !== undefined) patch((it) => it.pid === first, (it) => ({ ...it, queued: false }));
  };

  useEffect(() => {
    let alive = true;
    let timer;
    const connect = () => {
      setConn('connecting');
      let fresh = true; // what the chat shows stays until its session answers
      ws.current = stream(
        { op: 'attach', id },
        (m) => {
          if (fresh && m.type !== 'fatal') {
            fresh = false;
            setItems([]);
            setCommands([]);
            pending.current = [];
          }
          switch (m.type) {
            case 'update':
              if (m.update.sessionUpdate === 'available_commands_update') setCommands(m.update.availableCommands || []);
              else setItems((its) => applyUpdate(its, m.update, m));
              break;
            case 'user': setItems((its) => [...its, { ...userItem(blocksText(m.blocks), m), other: true }]); break;
            case 'attached': setState(m.state); setConn('up'); break;
            case 'state': setState(m.state); break;
            case 'request':
              setItems((its) => (its.some((it) => it.kind === 'req' && it.rid === m.rid) ? its
                : [...its, { kind: 'req', rid: m.rid, method: m.method, params: m.params, status: 'open' }]));
              break;
            case 'resolved':
              patch((it) => it.kind === 'req' && it.rid === m.rid,
                (it) => (it.status === 'open' ? { ...it, status: 'resolved', by: m.by } : { ...it, by: m.by }));
              break;
            case 'end': {
              const err = m.error;
              patch((it) => it.pid === m.pid, (it) => ({ ...it, queued: false }));
              pending.current = pending.current.filter((p) => p !== m.pid);
              unqueueFirst();
              if (err) setItems((its) => [...its, { kind: 'error', text: err }]);
              break;
            }
            case 'fatal':
              if (!m.retry && !m.message.startsWith(NOT_RUNNING)) { setFatal(m.message); alive = false; }
              break;
          }
        },
        () => {
          setConn('down');
          if (alive) timer = setTimeout(connect, RETRY_MS);
        },
      );
    };
    connect();
    return () => { alive = false; clearTimeout(timer); ws.current && ws.current.close(); };
  }, [id]);

  // A turn ended somewhere (another client's, or ours before its end arrives): the next of ours runs,
  // and a turn that did not end normally says why. Turns that ended before the tab opened are not shown.
  const seenTick = useRef(doneTick);
  useEffect(() => {
    if (!doneTick) return;
    unqueueFirst();
    if (doneTick === seenTick.current) return;
    seenTick.current = doneTick;
    const note = stopNote(doneData?.stopReason);
    if (note) setItems((its) => [...its, { kind: 'stop', text: note }]);
  }, [doneTick]);

  useEffect(() => {
    const el = scroller.current;
    if (el && el.scrollHeight - el.scrollTop - el.clientHeight < 200) el.scrollTop = el.scrollHeight;
  }, [items]);

  const st = info?.state || state;
  // A session that ended has left the snapshot: its header keeps saying where it was.
  const last = useRef(null);
  if (info) last.current = info;
  const at = info || last.current;
  const readOnly = READ_ONLY[st] || '';
  const canSend = up && conn === 'up' && !READ_ONLY[st];
  const working = info?.activity === 'working';

  // The slash command menu: while the text is `/` and the start of a name.
  const slash = /^\/(\S*)$/.exec(text);
  const matches = slash && !menuOff ? commands.filter((c) => c.name.startsWith(slash[1])) : [];
  const sel = Math.min(pick, matches.length - 1);
  const complete = (c) => { setText(`/${c.name} `); setPick(0); };
  const onKey = (e) => {
    if (matches.length) {
      if (e.key === 'ArrowDown') { e.preventDefault(); setPick((sel + 1) % matches.length); return; }
      if (e.key === 'ArrowUp') { e.preventDefault(); setPick((sel + matches.length - 1) % matches.length); return; }
      if (e.key === 'Escape') { e.preventDefault(); setMenuOff(true); return; }
      if (e.key === 'Tab' || (e.key === 'Enter' && !e.shiftKey)) { e.preventDefault(); complete(matches[sel]); return; }
    }
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); }
  };
  const chosen = commands.find((c) => text.startsWith(`/${c.name} `));

  const box = useRef(null);
  const send = () => {
    // From the box itself: what was typed last may not be rendered yet.
    const text = box.current.value;
    if (!text.trim() || !canSend) return;
    box.current.value = '';
    const pid = nextPid++;
    const queued = working || pending.current.length > 0;
    pending.current = [...pending.current, pid];
    setItems((its) => [...its, { kind: 'user', text, pid, queued }]);
    ws.current.send(JSON.stringify({ op: 'prompt', pid, blocks: [{ type: 'text', text }] }));
    setText('');
  };

  // A command brought me here: the focus goes to the open request, once the chat has it, or to the text box.
  const aimed = useRef(null);
  useEffect(() => {
    if (!aim || aimed.current === aim) return;
    const card = aim.request && scroller.current?.querySelector('.card.open');
    if (aim.request && !card && info?.activity === 'waiting') return;
    aimed.current = aim;
    (card || (box.current?.disabled ? scroller.current : box.current))?.focus();
  }, [aim, items, info?.activity]);

  const [finishing, setFinishing] = useState(false);
  const markDone = async () => {
    setFinishing(true);
    const err = await finish(info);
    setFinishing(false);
    if (!err) close(); else if (err !== 'cancelled') setItems((its) => [...its, { kind: 'error', text: err }]);
  };

  const blocks = toBlocks(items);
  if (conn === 'up' && info && info.activity !== 'idle') markLive(blocks);
  const item = ({ it, n }) => html`<${Item} it=${it} key=${n} sessionId=${id} up=${up} tools=${items}
    patch=${(f) => patch((x) => x === it || (x.kind === 'req' && x.rid === it.rid), f)} />`;

  if (fatal) return html`<div class="empty state">${fatal}</div>`;
  const setIcon = !at ? '' : `Set with dk ${at.owner.kind} icon ${at.where[0]}${at.machine ? `@${at.machine}` : ''}`;
  return html`
    <div class="chat-head" data-testid="chat-header">
      <${Icon} owner=${at?.owner} size=${28} title=${setIcon} />
      <span class="where" data-testid="chat-where">${at ? at.where.join(' › ') : plain(id).slice(0, 8)}</span>
      <${Machine} name=${machineOf(id)} />
      <span class="now" data-testid="chat-state"><${Activity} activity=${info?.activity} />
        ${(st || '').replace('_', ' ')}${info?.activity && info.activity !== 'idle' ? ` · ${info.activity}` : ''}</span>
    </div>
    <div class="chat" ref=${scroller} tabindex="-1" data-testid="chat">
      ${items.length === 0 && conn === 'up' && html`<div class="msg note">No messages yet.</div>`}
      ${blocks.map((b) => (b.run
        ? html`<${ToolRun} key=${b.key} run=${b.run} live=${b.live} working=${working} item=${item}
            open=${!!openRuns[b.key]} onToggle=${(open) => setOpenRuns((o) => ({ ...o, [b.key]: open }))} />`
        : item(b)))}
    </div>
    <div class="compose">
      ${away && html`<div class="info" data-testid="chat-away">${away.name} is away${away.reason ? `: ${away.reason}` : ''}</div>`}
      ${readOnly && html`<div class="info" data-testid="read-only">${readOnly}</div>`}
      ${matches.length > 0 && html`<div class="commands" data-testid="commands">${matches.map((c, n) => html`
        <div class=${`cmd${n === sel ? ' on' : ''}`} key=${c.name} data-testid="command"
          onMouseDown=${(e) => { e.preventDefault(); complete(c); }}>
          <b>/${c.name}</b> <span>${c.description || ''}</span>
        </div>`)}</div>`}
      ${chosen?.input?.hint && html`<div class="info" data-testid="command-hint">/${chosen.name} takes: ${chosen.input.hint}</div>`}
      <div class="box">
        <textarea ref=${box} data-testid="prompt" placeholder=${canSend ? (commands.length ? 'Message, or / for commands' : 'Message') : READ_ONLY[st] ? '' : 'Not connected'}
          value=${text} disabled=${!!READ_ONLY[st]}
          onInput=${(e) => { setText(e.target.value); setMenuOff(false); setPick(0); }}
          onKeyDown=${onKey}></textarea>
        ${working
          ? html`<button disabled=${!canSend} onClick=${() => ws.current.send(JSON.stringify({ op: 'cancel' }))} data-testid="stop">Stop</button>`
          : null}
        <button class="primary" disabled=${!canSend || !text.trim()} onClick=${send} data-testid="send">Send</button>
      </div>
      <div class="info" data-testid="chat-info" title=${(info?.launcher || []).join(' ')}>${info
        ? html`<b>${info.harness}</b>${info.model ? html` · <b data-testid="chat-model">${modelName(info.model)}</b>` : ''} · started by ${calledFor(snap, info.started_by, info)}`
        : ''}
        ${canFinish(info) && html`<button class="mini done" disabled=${!up || finishing} title="End this session; it leaves the sidebar"
            onClick=${markDone} data-testid="done">Done</button>`}</div>
    </div>`;
}

// Who sent a message, linked to its chat, and where the reply goes when that is not the sender.
function MessageHead({ from, replyTo, machine }) {
  const { sessions, open } = useContext(Nav);
  const snap = useContext(Snap);
  const who = (address) => {
    const a = here(address, machine);
    if (a.startsWith('user:')) return called(snap, a);
    if (a.startsWith('group:')) {
      return html`<a href="#" onClick=${(e) => { e.preventDefault(); open(`group:${onMachine(address.slice(6), machine)}`); }}>${a}</a>`;
    }
    const id = a.startsWith('bot:') ? findBot(snap, a.slice(4))?.main : a;
    const s = sessions[id];
    const label = a.startsWith('bot:') || !s ? (machineOf(a) ? `${plain(a)}@${machineOf(a)}` : a) : s.title;
    return s ? html`<a href="#" onClick=${(e) => { e.preventDefault(); open(id); }}>${label}</a>` : label;
  };
  return html`<div class="from" data-testid="msg-from">from ${who(from)}${replyTo && replyTo !== from && html` · reply to ${who(replyTo)}`}</div>`;
}

function Item({ it, sessionId, up, patch, tools }) {
  const snap = useContext(Snap);
  switch (it.kind) {
    case 'user': {
      // What I wrote needs no name.
      const head = it.from && (it.replyTo || !isMe(snap, here(it.from, machineOf(sessionId))));
      return html`<div class="msg user" data-testid="user-msg">${head && html`<${MessageHead} from=${it.from} replyTo=${it.replyTo} machine=${machineOf(sessionId)} />`}${it.from?.startsWith('group:') ? it.text.trimStart() : it.text}${it.queued && html`<span class="tag" data-testid="queued">queued</span>`}${it.other && !head && html`<span class="tag">another client</span>`}</div>`;
    }
    case 'agent': return html`<${Markdown} text=${it.text} />`;
    case 'thought': return html`<details class="msg thought"><summary>Thinking</summary>${it.text}</details>`;
    case 'tool': {
      const t = it.tool;
      const line = html`⚙ ${t.title} <span class=${`st ${t.status}`}>${t.status}</span>${changes(t) && html` <span class="chg">${changes(t)}</span>`}`;
      if (!hasDetails(t)) return html`<div class="msg tool" data-testid="tool">${line}</div>`;
      return html`<details class="msg tool" data-testid="tool"><summary>${line}</summary><${ToolDetails} t=${t} /></details>`;
    }
    case 'stop': return html`<div class="msg note stop" data-testid="stop-reason">${it.text}</div>`;
    case 'plan':
      return html`<div class="msg plan">${it.entries.map((e) => html`<div class=${e.status}>• ${e.content}</div>`)}</div>`;
    case 'error': return html`<div class="msg error">${it.text}</div>`;
    case 'req': {
      // A permission request's tool call: the one already in the chat, with what the request says over it.
      const call = it.params?.toolCall;
      const known = call && tools.find((t) => t.kind === 'tool' && t.id === call.toolCallId);
      const tool = call ? mergeTool(known?.tool || {}, call) : null;
      return html`<${RequestCard} it=${it} tool=${tool} sessionId=${sessionId} up=${up} patch=${patch} />`;
    }
    default: return null;
  }
}

function RequestCard({ it, tool, sessionId, up, patch }) {
  const snap = useContext(Snap);
  const [fields, setFields] = useState({});
  const card = useRef(null);
  const isPermission = it.method === 'session/request_permission';
  const answer = async (text) => {
    // What has the focus is about to be disabled. On the card, Tab goes on from here, and an answer that fails can be
    // given again.
    if (card.current?.contains(document.activeElement)) card.current.focus();
    patch((x) => ({ ...x, sending: true, err: '' }));
    const r = await op({ op: 'session_answer', id: sessionId, rid: it.rid, answer: text });
    patch((x) => (r.ok ? { ...x, sending: false, status: 'answered' } : { ...x, sending: false, err: r.error }));
  };
  if (it.status !== 'open') {
    return html`<div class="card closed" ref=${card} tabindex="-1" data-testid="request-closed">
      <div>${requestSummary(it)}</div>
      <div data-testid="resolved-by">${it.status === 'answered' ? 'answered' : `answered by ${called(snap, here(it.by, machineOf(sessionId)))}`}</div>
    </div>`;
  }
  const disabled = !up || it.sending;
  if (isPermission) {
    // The card has the focus first, so that nothing is chosen; the arrows then go through the options, and Enter
    // presses the one that has the focus.
    const arrows = (e) => {
      const by = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
      const options = [...card.current.querySelectorAll('.opts button:not(:disabled)')];
      if (!by || !options.length || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
      e.preventDefault();
      const at = options.indexOf(document.activeElement);
      options[at < 0 ? (by > 0 ? 0 : options.length - 1) : (at + by + options.length) % options.length].focus();
    };
    return html`<div class="card open" ref=${card} tabindex="-1" onKeyDown=${arrows} data-testid="request">
      <div class="title">Permission: ${tool?.title || 'a tool call'}</div>
      ${tool && hasDetails(tool) && html`<${ToolDetails} t=${tool} />`}
      <div class="opts">${(it.params?.options || []).map((o) => html`
        <button class=${(o.kind || '').startsWith('allow') ? 'allow' : (o.kind || '').startsWith('reject') ? 'reject' : ''}
          disabled=${disabled} onClick=${() => answer(o.optionId)} data-testid="option">${o.name}</button>`)}</div>
      ${it.err && html`<div class="err" data-testid="request-error">${it.err}</div>`}
    </div>`;
  }
  const schema = it.params?.requestedSchema || {};
  const props = Object.entries(schema.properties || {});
  const submit = (e) => {
    e.preventDefault();
    if (props.length === 1 && props[0][1].type === 'string') return answer(fields[props[0][0]] || '');
    const obj = {};
    for (const [k, p] of props) {
      const v = fields[k];
      if (v === undefined || v === '') continue;
      obj[k] = p.type === 'number' || p.type === 'integer' ? Number(v) : p.type === 'boolean' ? v === true || v === 'true' : v;
    }
    return answer(JSON.stringify(obj));
  };
  return html`<div class="card open" ref=${card} tabindex="-1" data-testid="request">
    <div class="title">${it.params?.message || 'Question'}</div>
    <form onSubmit=${submit}>
      ${props.map(([k, p]) => html`<label key=${k}>${p.title || k}${p.description ? ` (${p.description})` : ''}
        ${p.enum
          ? html`<select onChange=${(e) => setFields({ ...fields, [k]: e.target.value })}><option value=""></option>${p.enum.map((v) => html`<option>${v}</option>`)}</select>`
          : p.type === 'boolean'
            ? html`<input type="checkbox" onChange=${(e) => setFields({ ...fields, [k]: e.target.checked })} />`
            : html`<input data-testid="field" onInput=${(e) => setFields({ ...fields, [k]: e.target.value })} />`}
      </label>`)}
      <div><button class="primary" disabled=${disabled} data-testid="answer">Answer</button></div>
    </form>
    ${it.err && html`<div class="err" data-testid="request-error">${it.err}</div>`}
  </div>`;
}

// WebKit's Tab skips buttons and checkboxes unless they have a tabindex, as Safari does by default; the app runs in
// WebKit (docs/specs/app.md). Each without one of its own gets tabindex 0, so Tab reaches it as in Chromium.
const SKIPPED = ['button', 'select', 'input'].map((t) => `${t}:not([tabindex])`).join(', ');
const tabbable = (root) => {
  for (const b of root.querySelectorAll ? root.querySelectorAll(SKIPPED) : []) b.tabIndex = 0;
  if (root.matches?.(SKIPPED)) root.tabIndex = 0;
};
new MutationObserver((records) => {
  for (const r of records) for (const n of r.addedNodes) if (n.nodeType === 1) tabbable(n);
}).observe(document.body, { childList: true, subtree: true });

render(html`<${App} />`, document.getElementById('app'));
tabbable(document.body);
