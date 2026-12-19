// docket's GUI (docs/specs/gui.md). Everything goes through dk-web's bridge to dk serve:
// POST /api/op for one request, a WebSocket on /api/stream for `watch` and `attach`.

import { html, render, useState, useEffect, useRef, useMemo } from '/vendor/preact-htm.js';
import { marked } from '/vendor/marked.js';
import DOMPurify from '/vendor/purify.js';

const NOT_RUNNING = 'dk serve is not running; start it with dk serve';
const LOGIN = 'Not logged in: open the URL dk-web printed when it started.';
const RETRY_MS = 2000;
const READ_ONLY = {
  handed_over: 'This session was handed to its TUI; it is finished there.',
  ended: 'This session has ended.',
  error: 'This session failed; start a new one or fork it.',
};

// ---------- the bridge ----------

async function op(req) {
  try {
    const r = await fetch('/api/op', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(req),
    });
    if (r.status === 401) return { ok: false, error: LOGIN, status: 401 };
    return { ...(await r.json()), status: r.status };
  } catch {
    return { ok: false, error: 'dk-web is not reachable', status: 0 };
  }
}

function stream(req, onMessage, onClose) {
  const ws = new WebSocket(`ws://${location.host}/api/stream`);
  ws.onopen = () => ws.send(JSON.stringify(req));
  ws.onmessage = (e) => {
    let m;
    try { m = JSON.parse(e.data); } catch { return; }
    onMessage(m);
  };
  ws.onclose = onClose;
  return ws;
}

// ---------- helpers ----------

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

// Every session in a snapshot, by ID, with where it is.
function indexSessions(snap) {
  const map = {};
  if (!snap) return map;
  for (const b of snap.bots || []) {
    for (const s of b.sessions || []) map[s.id] = { ...s, bot: b.name, title: s.main ? b.name : `${b.name} · ${s.handle}` };
  }
  for (const p of snap.projects || []) {
    for (const w of p.workspaces || []) {
      for (const s of w.sessions || []) map[s.id] = { ...s, project: p.path, slug: w.slug, title: `${w.slug} · ${s.handle}` };
    }
  }
  return map;
}

// Spike (docs/spikes/terminal.md): every terminal in a snapshot, by tab key (`term:<id>`), with a title.
function indexTerminals(snap) {
  const map = {};
  if (!snap) return map;
  for (const b of snap.bots || []) {
    for (const t of b.terminals || []) map[`term:${t.id}`] = { ...t, title: `${b.name} · terminal` };
  }
  for (const p of snap.projects || []) {
    for (const w of p.workspaces || []) {
      for (const t of w.terminals || []) map[`term:${t.id}`] = { ...t, title: `${w.slug} · terminal` };
    }
  }
  return map;
}

const isTerm = (k) => k && k.startsWith('term:');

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
  const [snap, setSnap] = useState(null);
  const [conn, setConn] = useState('connecting'); // connecting | up | down | login
  const [notices, setNotices] = useState([]);
  const [done, setDone] = useState({}); // session ID -> number of session.done events seen
  const initial = useMemo(loadTabs, []);
  const [tabs, setTabs] = useState(initial.tabs);
  const [active, setActive] = useState(initial.active);

  useEffect(() => {
    let alive = true;
    let timer;
    let ws;
    const connect = async () => {
      const ping = await op({ op: 'ping' });
      if (!alive) return;
      if (ping.status === 401) { setConn('login'); return; }
      ws = stream(
        { op: 'watch' },
        (m) => {
          if (m.type === 'snapshot') { setSnap(m.snapshot); setConn('up'); }
          else if (m.type === 'fatal') setConn('down');
          else if (m.type === 'event') {
            const ev = m.event;
            if (ev.event === 'notify') {
              setNotices((n) => [{ key: `${ev.time}-${Math.random()}`, time: ev.time, text: ev.data?.text, from: ev.data?.from, space: ev.space }, ...n]);
            }
            if (ev.event === 'session.done' && ev.session) {
              setDone((d) => ({ ...d, [ev.session.id]: (d[ev.session.id] || 0) + 1 }));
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

  const sessions = useMemo(() => indexSessions(snap), [snap]);
  const terminals = useMemo(() => indexTerminals(snap), [snap]);
  const needs = Object.values(sessions).filter((s) => s.started_by === 'me' && s.activity === 'waiting');

  const open = (key) => {
    setTabs((t) => (t.includes(key) ? t : [...t, key]));
    setActive(key);
  };
  const close = (key) => {
    setTabs((t) => {
      const next = t.filter((k) => k !== key);
      if (active === key) setActive(next[next.length - 1] || null);
      return next;
    });
  };
  const up = conn === 'up';
  const banner = conn === 'login' ? LOGIN : conn === 'down' ? NOT_RUNNING : '';

  return html`
    <div class="layout">
      <div class="banner" data-testid="banner">${banner}</div>
      <${Sidebar} snap=${snap} active=${active} open=${open} needsCount=${needs.length + notices.length} up=${up} />
      <div class="main">
        <div class="tabs">
          ${tabs.map((k) => html`
            <div class=${`tab ${k === active ? 'active' : ''}`} onClick=${() => setActive(k)} key=${k} data-testid="tab">
              ${k === 'needs' ? 'Needs you'
                : isTerm(k) ? html`<span class="termicon">${'>_'}</span> ${terminals[k]?.title || `terminal ${k.slice(5)}`}`
                : html`<${Activity} activity=${sessions[k]?.activity} /> ${sessions[k]?.title || k.slice(0, 8)}`}
              <span class="x" title="Close" onClick=${(e) => { e.stopPropagation(); close(k); }}>×</span>
            </div>`)}
        </div>
        <div class="pane">
          ${!active && html`<div class="empty">Pick a bot or a session on the left.</div>`}
          ${active === 'needs' && html`<${Needs} needs=${needs} notices=${notices} open=${open}
              dismiss=${(key) => setNotices((n) => n.filter((x) => x.key !== key))} />`}
          ${tabs.filter((k) => k !== 'needs').map((k) => html`
            <div key=${k} style=${{ display: k === active ? 'contents' : 'none' }}>
              ${isTerm(k)
                ? html`<${TerminalView} id=${k.slice(5)} visible=${k === active} up=${up} close=${() => close(k)} />`
                : html`<${Chat} id=${k} info=${sessions[k]} up=${up} doneTick=${done[k] || 0} />`}
            </div>`)}
        </div>
      </div>
    </div>`;
}

// ---------- sidebar ----------

function Sidebar({ snap, active, open, needsCount, up }) {
  const [form, setForm] = useState(null); // the workspace with an open "New session" form
  if (!snap) return html`<div class="side"><div class="row meta">Connecting…</div></div>`;
  return html`
    <div class="side">
      <div class=${`row needs ${active === 'needs' ? 'active' : ''}`} onClick=${() => open('needs')} data-testid="needs-row">
        <span class="name">Needs you</span>
        ${needsCount > 0 && html`<span class="count" data-testid="needs-count">${needsCount}</span>`}
      </div>
      <h3>Bots</h3>
      ${snap.bots.length === 0 && html`<div class="row meta">No bots yet: dk bot new</div>`}
      ${snap.bots.map((b) => html`<${BotRows} b=${b} active=${active} open=${open} up=${up} key=${b.path} />`)}
      <h3>Projects</h3>
      ${snap.projects.length === 0 && html`<div class="row meta">No projects yet: dk init</div>`}
      ${snap.projects.map((p) => html`
        <div key=${p.path}>
          <div class="row l1" title=${p.path}><span class="name">${p.name}</span>${!p.available && html`<span class="meta">unavailable</span>`}</div>
          ${p.workspaces.map((w) => html`
            <div key=${w.slug}>
              <div class="row l2" title=${w.title || w.slug} data-testid=${`ws-${w.slug}`}>
                <${Activity} activity=${busiest(w.sessions)} />
                <span class="name">${w.slug}</span>
                ${w.state !== 'active' && html`<span class="meta">${w.state}</span>`}
                ${w.state === 'active' && html`<${TermButton} req=${{ space: w.slug, project: p.path }} up=${up} open=${open} />`}
                ${w.state === 'active' && html`<button class="mini" disabled=${!up} title="New session"
                    onClick=${() => setForm(form === `${p.path}/${w.slug}` ? null : `${p.path}/${w.slug}`)}>+</button>`}
              </div>
              <${Prs} prs=${w.prs} />
              ${form === `${p.path}/${w.slug}` && html`<${NewSession} project=${p.path} slug=${w.slug} up=${up}
                  done=${(id) => { setForm(null); open(id); }} />`}
              ${w.sessions.map((s) => html`<${SessionRow} s=${s} cls="l3" active=${active} open=${open} key=${s.id} />`)}
              ${(w.terminals || []).map((t) => html`<${TermRow} t=${t} cls="l3" active=${active} open=${open} key=${t.id} />`)}
            </div>`)}
        </div>`)}
    </div>`;
}

function SessionRow({ s, cls, active, open, label }) {
  return html`
    <div class=${`row ${cls} ${active === s.id ? 'active' : ''}`} onClick=${() => open(s.id)} data-testid=${`session-${s.id}`}>
      <${Activity} activity=${s.activity} />
      <span class="name">${label || s.handle}</span>
      <${StateTag} state=${s.state} />
      <span class="meta">${s.harness} · ${s.started_by}</span>
    </div>`;
}

function BotRows({ b, active, open, up }) {
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  if (b.status !== 'ok') {
    return html`<div class="row l1" title=${JSON.stringify(b.reason)}><span class="name">${b.name || b.path}</span><span class="meta">${b.status}</span></div>`;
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
      <div class=${`row l1 ${main && active === main.id ? 'active' : ''}`} onClick=${() => main && open(main.id)} title=${b.path} data-testid=${`bot-${b.name}`}>
        <${Activity} activity=${busiest(b.sessions)} />
        <span class="name">${b.name}</span>
        ${!main && html`<button class="mini" disabled=${!up || busy} onClick=${(e) => { e.stopPropagation(); act({ op: 'bot_start', name: b.name }); }}>Start</button>`}
        ${main && html`<button class="mini" disabled=${!up || busy} title="Start a new main session"
            onClick=${(e) => { e.stopPropagation(); act({ op: 'bot_clear', name: b.name }); }}>Clear</button>`}
        <${TermButton} req=${{ space: `bot:${b.name}` }} up=${up} open=${open} />
      </div>
      ${err && html`<div class="row l2 state">${err}</div>`}
      ${b.sessions.filter((s) => !s.main).map((s) => html`<${SessionRow} s=${s} cls="l2" active=${active} open=${open} key=${s.id} />`)}
      ${(b.terminals || []).map((t) => html`<${TermRow} t=${t} cls="l2" active=${active} open=${open} key=${t.id} />`)}
    </div>`;
}

// ---------- spikes: PRs (docs/spikes/prs.md) and terminals (docs/spikes/terminal.md) ----------

function Prs({ prs }) {
  const repos = Object.entries(prs?.repos || {});
  const items = [];
  for (const [repo, r] of repos) {
    if (r.error) {
      items.push(html`<span class="pr err" title=${r.error} key=${repo}>${repo}: forge error</span>`);
      continue;
    }
    for (const pr of r.prs || []) {
      const state = pr.draft && pr.state === 'open' ? 'draft' : pr.state;
      const checks = { pass: '✓', fail: '✗', pending: '…' }[pr.checks] || '';
      const label = repos.length > 1 ? `${repo}#${pr.number}` : `#${pr.number}`;
      items.push(html`<a class=${`pr ${state}`} href=${pr.url} target="_blank" rel="noopener"
          title=${`${pr.title}\n${state}${pr.review ? ` · ${pr.review.replace('_', ' ')}` : ''}${pr.checks ? ` · checks ${pr.checks}` : ''}`}
          key=${`${repo}-${pr.number}`} data-testid="pr">${label} ${state}${checks && html` <span class=${`checks ${pr.checks}`}>${checks}</span>`}</a>`);
    }
  }
  if (items.length === 0) return null;
  return html`<div class="prs" title=${prs.checked ? `checked ${new Date(prs.checked).toLocaleTimeString()}` : ''}>${items}</div>`;
}

function TermButton({ req, up, open }) {
  const [busy, setBusy] = useState(false);
  const start = async (e) => {
    e.stopPropagation();
    setBusy(true);
    const r = await op({ op: 'term_new', ...req });
    setBusy(false);
    if (r.ok) open(`term:${r.data.id}`); else alert(r.error);
  };
  return html`<button class="mini" disabled=${!up || busy} title="New terminal" onClick=${start} data-testid="new-terminal">${'>_'}</button>`;
}

function TermRow({ t, cls, active, open }) {
  const key = `term:${t.id}`;
  return html`
    <div class=${`row ${cls} ${active === key ? 'active' : ''}`} onClick=${() => open(key)} data-testid=${`terminal-${t.id}`}>
      <span class="termicon">${'>_'}</span>
      <span class="name">terminal</span>
      <span class="meta">${t.id}</span>
    </div>`;
}

let ghostty = null;
function loadGhostty() {
  if (!ghostty) ghostty = import('/vendor/ghostty-web.js').then(async (m) => { await m.init(); return m; });
  return ghostty;
}

function bytesOf(b64) {
  const s = atob(b64);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}

function TerminalView({ id, visible, up, close }) {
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
      t.open(box.current);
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
            else if (m.type === 'fatal' && m.message !== NOT_RUNNING) { done = true; setStatus('gone'); setMsg(m.message); }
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

  const kill = async () => { await op({ op: 'term_kill', id }); };
  return html`
    <div class="termwrap" data-testid="terminal">
      <div class="termbar">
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

function NewSession({ project, slug, up, done }) {
  const [prompt, setPrompt] = useState('');
  const [harness, setHarness] = useState('');
  const [err, setErr] = useState('');
  const [busy, setBusy] = useState(false);
  const submit = async (e) => {
    e.preventDefault();
    setBusy(true); setErr('');
    const req = { op: 'session_new', space: slug, project };
    if (prompt.trim()) req.prompt = prompt;
    if (harness.trim()) req.harness = harness.trim();
    const r = await op(req);
    setBusy(false);
    if (r.ok) done(r.data); else setErr(r.error);
  };
  return html`
    <form onSubmit=${submit} data-testid="new-session">
      <textarea rows="3" placeholder="Prompt (optional)" value=${prompt} onInput=${(e) => setPrompt(e.target.value)}></textarea>
      <input placeholder="Harness (optional)" value=${harness} onInput=${(e) => setHarness(e.target.value)} />
      <button class="primary" disabled=${!up || busy}>Start session</button>
      ${err && html`<div class="state">${err}</div>`}
    </form>`;
}

// ---------- needs you ----------

function Needs({ needs, notices, open, dismiss }) {
  if (needs.length === 0 && notices.length === 0) {
    return html`<div class="empty">Nothing needs you.</div>`;
  }
  return html`
    <div class="needs-list">
      ${needs.map((s) => html`
        <div class="entry" onClick=${() => open(s.id)} key=${s.id} data-testid="needs-entry">
          <div class="where">${s.title} · ${s.harness}</div>
          <div class="what">${requestSummary(s.request)}</div>
        </div>`)}
      ${notices.map((n) => html`
        <div class="entry" key=${n.key} data-testid="notice">
          <span class="actions"><button class="mini" onClick=${() => dismiss(n.key)}>Dismiss</button></span>
          <div class="where">${n.from || 'notify'}${n.space ? ` · ${n.space.name}` : ''} · ${new Date(n.time).toLocaleTimeString()}</div>
          <div class="what">${n.text}</div>
        </div>`)}
    </div>`;
}

// ---------- chat ----------

let nextPid = 1;

// Fold one ACP session/update into the chat's items.
function applyUpdate(items, u) {
  const last = items[items.length - 1];
  const text = u.content?.type === 'text' ? u.content.text : u.content ? `[${u.content.type}]` : '';
  switch (u.sessionUpdate) {
    case 'user_message_chunk':
      if (last?.kind === 'user' && last.fromLog) return [...items.slice(0, -1), { ...last, text: last.text + text }];
      return [...items, { kind: 'user', text, fromLog: true }];
    case 'agent_message_chunk':
    case 'agent_thought_chunk': {
      const kind = u.sessionUpdate === 'agent_message_chunk' ? 'agent' : 'thought';
      if (last?.kind === kind) return [...items.slice(0, -1), { ...last, text: last.text + text }];
      return [...items, { kind, text }];
    }
    case 'tool_call':
      return [...items, { kind: 'tool', id: u.toolCallId, title: u.title || 'tool call', status: u.status || 'pending' }];
    case 'tool_call_update':
      return items.map((it) => (it.kind === 'tool' && it.id === u.toolCallId
        ? { ...it, title: u.title || it.title, status: u.status || it.status } : it));
    case 'plan':
      if (last?.kind === 'plan') return [...items.slice(0, -1), { kind: 'plan', entries: u.entries || [] }];
      return [...items, { kind: 'plan', entries: u.entries || [] }];
    default:
      return items;
  }
}

function Markdown({ text }) {
  const h = useMemo(() => DOMPurify.sanitize(marked.parse(text || '')), [text]);
  return html`<div class="msg agent" dangerouslySetInnerHTML=${{ __html: h }}></div>`;
}

function Chat({ id, info, up, doneTick }) {
  const [items, setItems] = useState([]);
  const [state, setState] = useState(null);
  const [conn, setConn] = useState('connecting');
  const [text, setText] = useState('');
  const [fatal, setFatal] = useState('');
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
      setItems([]);
      pending.current = [];
      ws.current = stream(
        { op: 'attach', id },
        (m) => {
          switch (m.type) {
            case 'update': setItems((its) => applyUpdate(its, m.update)); break;
            case 'user': setItems((its) => [...its, { kind: 'user', text: blocksText(m.blocks), other: true }]); break;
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
              if (m.message !== NOT_RUNNING) { setFatal(m.message); alive = false; }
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

  // A turn ended somewhere (another client's, or ours before its end arrives): the next of ours runs.
  useEffect(() => { if (doneTick) unqueueFirst(); }, [doneTick]);

  useEffect(() => {
    const el = scroller.current;
    if (el && el.scrollHeight - el.scrollTop - el.clientHeight < 200) el.scrollTop = el.scrollHeight;
  }, [items]);

  const st = info?.state || state;
  const readOnly = READ_ONLY[st] || '';
  const canSend = up && conn === 'up' && !READ_ONLY[st];
  const working = info?.activity === 'working';

  const send = () => {
    if (!text.trim() || !canSend) return;
    const pid = nextPid++;
    const queued = working || pending.current.length > 0;
    pending.current = [...pending.current, pid];
    setItems((its) => [...its, { kind: 'user', text, pid, queued }]);
    ws.current.send(JSON.stringify({ op: 'prompt', pid, blocks: [{ type: 'text', text }] }));
    setText('');
  };

  if (fatal) return html`<div class="empty state">${fatal}</div>`;
  return html`
    <div class="chat" ref=${scroller} data-testid="chat">
      ${items.length === 0 && conn === 'up' && html`<div class="msg note">No messages yet.</div>`}
      ${items.map((it, n) => html`<${Item} it=${it} key=${n} sessionId=${id} up=${up}
          patch=${(f) => patch((x) => x === it || (x.kind === 'req' && x.rid === it.rid), f)} />`)}
    </div>
    <div class="compose">
      ${readOnly && html`<div class="info" data-testid="read-only">${readOnly}</div>`}
      <div class="box">
        <textarea data-testid="prompt" placeholder=${canSend ? 'Message' : READ_ONLY[st] ? '' : 'Not connected'}
          value=${text} disabled=${!!READ_ONLY[st]}
          onInput=${(e) => setText(e.target.value)}
          onKeyDown=${(e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); } }}></textarea>
        ${working
          ? html`<button disabled=${!canSend} onClick=${() => ws.current.send(JSON.stringify({ op: 'cancel' }))} data-testid="stop">Stop</button>`
          : null}
        <button class="primary" disabled=${!canSend || !text.trim()} onClick=${send} data-testid="send">Send</button>
      </div>
      <div class="info">${info ? `${info.harness} · started by ${info.started_by} · ${st}` : st || ''}</div>
    </div>`;
}

function Item({ it, sessionId, up, patch }) {
  switch (it.kind) {
    case 'user':
      return html`<div class="msg user" data-testid="user-msg">${it.text}${it.queued && html`<span class="tag" data-testid="queued">queued</span>`}${it.other && html`<span class="tag">another client</span>`}</div>`;
    case 'agent': return html`<${Markdown} text=${it.text} />`;
    case 'thought': return html`<details class="msg thought"><summary>Thinking</summary>${it.text}</details>`;
    case 'tool': return html`<div class="msg tool">⚙ ${it.title} <span class=${`st ${it.status}`}>${it.status}</span></div>`;
    case 'plan':
      return html`<div class="msg plan">${it.entries.map((e) => html`<div class=${e.status}>• ${e.content}</div>`)}</div>`;
    case 'error': return html`<div class="msg error">${it.text}</div>`;
    case 'req': return html`<${RequestCard} it=${it} sessionId=${sessionId} up=${up} patch=${patch} />`;
    default: return null;
  }
}

function RequestCard({ it, sessionId, up, patch }) {
  const [fields, setFields] = useState({});
  const isPermission = it.method === 'session/request_permission';
  const answer = async (text) => {
    patch((x) => ({ ...x, sending: true, err: '' }));
    const r = await op({ op: 'session_answer', id: sessionId, rid: it.rid, answer: text });
    patch((x) => (r.ok ? { ...x, sending: false, status: 'answered' } : { ...x, sending: false, err: r.error }));
  };
  if (it.status !== 'open') {
    return html`<div class="card closed" data-testid="request-closed">
      <div>${requestSummary(it)}</div>
      <div data-testid="resolved-by">${it.status === 'answered' ? 'answered' : `answered by ${it.by}`}</div>
    </div>`;
  }
  const disabled = !up || it.sending;
  if (isPermission) {
    return html`<div class="card" data-testid="request">
      <div class="title">Permission: ${it.params?.toolCall?.title || 'a tool call'}</div>
      <div class="opts">${(it.params?.options || []).map((o) => html`
        <button disabled=${disabled} onClick=${() => answer(o.optionId)} data-testid="option">${o.name}</button>`)}</div>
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
  return html`<div class="card" data-testid="request">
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

render(html`<${App} />`, document.getElementById('app'));
