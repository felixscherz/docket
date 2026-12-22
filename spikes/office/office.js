// Spike (docs/spikes/office.md): draws `dk watch` snapshots as an office seen from above.
// The world is drawn at one pixel per pixel into `scene` and scaled up by a whole number.
import { sprite, look, shade, hash, text, textWidth, fit, INK } from '/sprites.js';

const $ = (id) => document.getElementById(id);
const canvas = $('world');
const screen = canvas.getContext('2d');
const scene = document.createElement('canvas');
const g = scene.getContext('2d');
const ground = document.createElement('canvas'); // everything that only changes with the layout
const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;

const WALL = 26; // the height of a room's back wall
const HALL = 22;
const YARD = 24; // grass around the building
const SEAT = 22;
const FLOORS = [['#c79a63', '#b98a55'], ['#a9b0b8', '#9aa2ac'], ['#b9826a', '#ab755e'], ['#93a58c', '#86987f']];

let snap = null;
let office = null; // the layout: rooms with tables, desks and seats
const people = new Map(); // session ID -> where it is and what it looks like
const said = new Map(); // session ID -> a notification shown as a speech bubble
let picked = null; // what the dialogue box is about: {kind, id}
let cam = { x: 0, y: 0, zoom: 0, auto: true };

// ---------- layout ----------

const seatsPerSide = (t) => Math.max(2, Math.ceil((t.slots || 0) / 2));
const tableW = (t) => seatsPerSide(t) * SEAT + 4;
const CELL_H = 68;

const memory = new Map(); // a table's or desk's key -> its seats' session IDs, so nobody changes seats
function seatOrder(key, sessions) {
  const ids = sessions.map((s) => s.id);
  const seats = (memory.get(key) || []).map((id) => (ids.includes(id) ? id : null));
  for (const id of ids) {
    if (seats.includes(id)) continue;
    const free = seats.indexOf(null);
    if (free >= 0) seats[free] = id; else seats.push(id);
  }
  while (seats.length && seats[seats.length - 1] === null) seats.pop();
  memory.set(key, seats);
  return seats;
}

function projectRoom(p) {
  const tables = p.workspaces.map((w) => ({ key: `ws:${p.path}/${w.slug}`, label: w.slug, ws: w, sessions: w.sessions }));
  if (p.sessions?.length) tables.unshift({ key: `project:${p.path}`, label: 'folder', counter: true, sessions: p.sessions });
  for (const t of tables) { t.seats = seatOrder(t.key, t.sessions); t.slots = t.seats.length; t.w = tableW(t); }
  const cols = Math.max(1, Math.ceil(Math.sqrt(tables.length)));
  const colW = Array.from({ length: cols }, (_, c) => Math.max(0, ...tables.filter((_, i) => i % cols === c).map((t) => t.w + 22)));
  const rowN = Math.max(1, Math.ceil(tables.length / cols));
  return { kind: 'project', key: `project:${p.path}`, name: p.name, icon: p.icon, project: p, tables, cols, colW, rowN,
    minW: Math.max(110, colW.reduce((a, b) => a + b, 0) + 20, textWidth(p.name) + 60), minH: WALL + rowN * CELL_H + 20 };
}

function botRoom(bots, width) {
  const desks = bots.map((b) => {
    const main = (b.sessions || []).find((s) => s.main);
    const key = `bot:${b.name || b.path}`;
    const seats = seatOrder(key, (b.sessions || []).filter((s) => !s.main));
    return { key, label: b.name || b.path, bot: b, main, seats, w: 62 + Math.ceil(seats.length / 2) * 13 };
  });
  const rows = [[]];
  let x = 0;
  for (const d of desks) {
    if (x + d.w > width - 24 && rows[rows.length - 1].length) { rows.push([]); x = 0; }
    rows[rows.length - 1].push(d);
    x += d.w;
  }
  return { kind: 'bots', key: 'bots', name: 'bots', desks, rows, minH: WALL + rows.length * 62 + 14 };
}

function arrange(target) {
  const rooms = snap.projects.map(projectRoom);
  const shelves = [];
  let shelf = null;
  let x = 0;
  for (const r of rooms) {
    if (!shelf || x + r.minW > target) { shelf = []; shelves.push(shelf); x = 0; }
    shelf.push(r);
    x += r.minW + 8;
  }
  const width = Math.max(240, ...shelves.map((s) => s.reduce((a, r) => a + r.minW + 8, -8)));
  const bots = botRoom(snap.bots, width);
  const left = YARD + 6 + HALL; // the corridor runs down the left side
  let y = YARD + 6;
  const all = [];
  const place = (r, rx, w, h) => { Object.assign(r, { x: rx, y, w, h, hall: y + h + HALL / 2 + 4, door: rx + Math.round(w / 2) }); all.push(r); };
  place(bots, left, width, bots.minH);
  y += bots.minH + HALL;
  for (const s of shelves) {
    const h = Math.max(...s.map((r) => r.minH));
    const spare = width - s.reduce((a, r) => a + r.minW + 8, -8);
    let rx = left;
    s.forEach((r, i) => {
      const w = i === s.length - 1 ? left + width - rx : r.minW + Math.floor(spare / s.length);
      place(r, rx, w, h);
      rx += w + 8;
    });
    y += h + HALL;
  }
  const o = { rooms: all, w: left + width + 6 + YARD, h: y + 6 + YARD, corridor: YARD + 6 + HALL / 2, bottom: y + 6 };
  for (const r of all) (r.kind === 'bots' ? seatBots : seatPeople)(r, o);
  return o;
}

function seatPeople(r) {
  const used = r.colW.reduce((a, b) => a + b, 0);
  const gap = Math.floor((r.w - used) / (r.cols + 1));
  const rowGap = Math.floor((r.h - WALL - 14 - r.rowN * CELL_H) / (r.rowN + 1));
  r.places = new Map();
  r.tables.forEach((t, i) => {
    const c = i % r.cols;
    const row = Math.floor(i / r.cols);
    const cx = r.x + gap * (c + 1) + r.colW.slice(0, c).reduce((a, b) => a + b, 0);
    t.x = cx + Math.floor((r.colW[c] - t.w) / 2);
    t.y = r.y + WALL + rowGap * (row + 1) + row * CELL_H + 24;
    t.h = 20;
    t.aisle = t.x - 9;
    t.seats.forEach((id, k) => {
      // The first two sit behind the table facing us, the next two in front of it, and so on.
      const top = k % 4 < 2;
      const col = Math.floor(k / 4) * 2 + (k % 2);
      if (id) r.places.set(id, { x: t.x + 2 + col * SEAT + SEAT / 2, y: top ? t.y + 3 : t.y + t.h + 11, back: !top, table: t, room: r, aisle: t.aisle });
    });
  });
}

function seatBots(r) {
  r.places = new Map();
  r.rows.forEach((row, j) => {
    const spare = Math.floor((r.w - row.reduce((a, d) => a + d.w, 0)) / (row.length + 1));
    let x = r.x + spare;
    for (const d of row) {
      d.x = x + 8;
      d.y = r.y + WALL + 24 + j * 62;
      if (d.main) r.places.set(d.main.id, { x: d.x + 21, y: d.y + 3, desk: d, room: r, aisle: d.x - 5 });
      d.seats.forEach((id, k) => {
        if (id) r.places.set(id, { x: d.x + 53 + Math.floor(k / 2) * 13, y: d.y + 6 + (k % 2) * 15, desk: d, room: r, aisle: d.x - 5, mini: true });
      });
      x += d.w + spare;
    }
  });
}

// ---------- the building ----------

function rect(c, x, y, w, h, color) { c.fillStyle = color; c.fillRect(Math.round(x), Math.round(y), Math.round(w), Math.round(h)); }

const GREEN = { G: '#4f8a4c', L: '#6fae5a', D: '#38683f', W: '#5b3a29', O: INK, R: '#c2622d' };

// A tile of grass, for the yard and for everything around the office.
const grass = document.createElement('canvas');
grass.width = grass.height = 96;
{
  const c = grass.getContext('2d');
  rect(c, 0, 0, 96, 96, '#477a48');
  for (let i = 0; i < 90; i++) {
    const h = hash(`grass${i}`);
    rect(c, h % 96, (h >>> 9) % 95, 1, 2, h & 64 ? '#548b52' : '#3d6c41');
  }
}

function drawGround(o) {
  ground.width = o.w;
  ground.height = o.h;
  const c = ground.getContext('2d');
  c.fillStyle = c.createPattern(grass, 'repeat');
  c.fillRect(0, 0, o.w, o.h);
  // The building: outer wall, corridor and halls.
  const b = { x: YARD, y: YARD, w: o.w - 2 * YARD, h: o.h - 2 * YARD };
  rect(c, b.x + 5, b.y + 6, b.w, b.h, '#2f5335');
  rect(c, b.x, b.y, b.w, b.h, INK);
  rect(c, b.x + 2, b.y + 2, b.w - 4, b.h - 4, '#6d5c7d');
  rect(c, b.x + 5, b.y + 5, b.w - 10, b.h - 10, '#d8cbb3');
  for (let y = b.y + 5; y < b.y + b.h - 5; y += 12) {
    for (let x = b.x + 5 + (((y - b.y) / 12) % 2 ? 12 : 0); x < b.x + b.w - 5; x += 24) {
      rect(c, x, y, Math.min(12, b.x + b.w - 5 - x), Math.min(12, b.y + b.h - 5 - y), '#cdbfa5');
    }
  }
  // The entrance, at the end of the corridor, and the path to it.
  rect(c, o.corridor - 10, o.bottom - 6, 20, o.h - o.bottom + 6, '#c9b48f');
  for (let y = o.bottom + 2; y < o.h; y += 7) rect(c, o.corridor - 10, y, 20, 1, '#a8926d');
  rect(c, o.corridor - 8, o.bottom - 12, 16, 6, '#a63d40');
  for (const r of o.rooms) drawRoom(c, r);
  for (let i = 0; i < Math.floor((o.w - 24) / 24); i++) {
    const h = hash(`tree${i}`);
    const x = 4 + i * 24 + (h % 8);
    const t = sprite('tree', GREEN);
    if (h % 3) c.drawImage(t, x, 1 + (h >>> 5) % 6);
    if (h % 4 && Math.abs(x + 8 - o.corridor) > 24) c.drawImage(t, x, o.h - 19 + (h >>> 8) % 4);
  }
}

function drawRoom(c, r) {
  const closed = r.project && !r.project.available;
  const color = r.icon?.color || '#6d5c7d';
  const [f1, f2] = r.kind === 'bots' ? ['#54607a', '#4c5770'] : FLOORS[hash(r.key) % FLOORS.length];
  rect(c, r.x, r.y, r.w, r.h, INK);
  rect(c, r.x + 1, r.y + 1, r.w - 2, r.h - 2, '#6d5c7d');
  rect(c, r.x + 4, r.y + WALL, r.w - 8, r.h - WALL - 4, f1);
  const planks = r.kind !== 'bots' && hash(r.key) % 2 === 0;
  for (let y = r.y + WALL, n = 0; y < r.y + r.h - 4; y += 8, n++) {
    if (planks) {
      rect(c, r.x + 4, y, r.w - 8, 1, f2);
      for (let x = r.x + 4 + ((n * 17) % 40); x < r.x + r.w - 4; x += 40) rect(c, x, y, 1, Math.min(8, r.y + r.h - 4 - y), f2);
    } else {
      for (let x = r.x + 4 + (n % 2) * 8; x < r.x + r.w - 4; x += 16) rect(c, x, y, Math.min(8, r.x + r.w - 4 - x), Math.min(8, r.y + r.h - 4 - y), f2);
    }
  }
  // The back wall, with a stripe in the project's colour, and its shadow on the floor.
  rect(c, r.x + 4, r.y + 3, r.w - 8, WALL - 3, r.kind === 'bots' ? '#8b97b5' : '#e9dcc0');
  rect(c, r.x + 4, r.y + WALL - 5, r.w - 8, 3, r.kind === 'bots' ? '#ffcf4a' : color);
  rect(c, r.x + 4, r.y + WALL - 2, r.w - 8, 2, INK);
  rect(c, r.x + 4, r.y + WALL, r.w - 8, 3, '#1d162833');
  // The door.
  rect(c, r.door - 9, r.y + r.h - 4, 18, 4, f1);
  rect(c, r.door - 8, r.y + r.h - 10, 16, 5, shade(color, -0.2));
  // The sign: icon and name, over the wall.
  const name = fit(r.name, r.w - 40);
  const sw = textWidth(name) + (r.icon ? 17 : 8);
  const sx = r.x + Math.round((r.w - sw) / 2);
  rect(c, sx - 1, r.y + 5, sw + 2, 13, INK);
  rect(c, sx, r.y + 6, sw, 11, '#2f2740');
  if (r.icon) {
    rect(c, sx + 1, r.y + 7, 9, 9, color);
    const t = [...(r.icon.text || '')].slice(0, 1).join('');
    if (/^[\w]$/.test(t)) text(c, t, sx + 1 + Math.round((9 - textWidth(t)) / 2), r.y + 9, '#ffffff');
  }
  text(c, name, sx + (r.icon ? 13 : 4), r.y + 9, '#f4ecd8');
  // Windows, where the sign leaves room.
  for (const wx of [r.x + 12, r.x + r.w - 30]) {
    if (wx + 20 > sx - 2 && wx < sx + sw + 4) continue;
    rect(c, wx, r.y + 6, 18, 12, INK);
    rect(c, wx + 1, r.y + 7, 16, 10, '#8fd0e8');
    rect(c, wx + 3, r.y + 7, 3, 10, '#b9e6f2');
    rect(c, wx + 9, r.y + 7, 1, 10, INK);
  }
  const plant = sprite('plant', GREEN);
  c.drawImage(plant, r.x + 6, r.y + r.h - 17);
  if (hash(r.key) % 2 || r.kind === 'bots') c.drawImage(plant, r.x + r.w - 17, r.y + r.h - 17);
  if (closed) {
    rect(c, r.x + 4, r.y + WALL, r.w - 8, r.h - WALL - 4, '#1d1628cc');
    const t = 'closed';
    text(c, t, r.x + (r.w - textWidth(t)) / 2, r.y + r.h / 2 + 8, '#b9aecb');
  } else if (r.kind === 'project' && !r.tables.length) {
    const t = 'no workspaces';
    text(c, t, r.x + (r.w - textWidth(t)) / 2, r.y + r.h / 2 + 8, shade(f2, -0.45));
  }
}

// ---------- people ----------

const entrance = (o) => [o.corridor, o.h - 4];
// From a seat to the hall outside its room.
const wayOut = (s) => [[s.x, s.y], [s.aisle, s.y], [s.aisle, s.room.y + s.room.h - 8], [s.room.door, s.room.y + s.room.h - 8], [s.room.door, s.room.hall]];
function route(from, to, o) {
  const a = from ? wayOut(from) : [entrance(o)];
  const b = to ? wayOut(to).reverse() : [entrance(o)];
  return [...a, [o.corridor, a[a.length - 1][1]], [o.corridor, b[0][1]], ...b];
}
function walk(p, path) {
  let len = 0;
  for (let i = 1; i < path.length; i++) len += Math.hypot(path[i][0] - path[i - 1][0], path[i][1] - path[i - 1][1]);
  p.path = calm ? null : path.slice(1);
  if (!calm) [p.x, p.y] = path[0];
  p.speed = Math.max(60, len / 6);
}

function botColor(who) {
  const b = who?.startsWith('bot:') && snap.bots.find((x) => x.name === who.slice(4));
  return b ? b.icon?.color || '#8b97b5' : null;
}

function update(next) {
  const first = !snap;
  snap = next;
  const w = innerWidth;
  const h = innerHeight;
  // The building's width that lets the whole office be drawn largest.
  let best = null;
  for (let t = 220; t <= 1500; t += 40) {
    const o = arrange(t);
    const s = Math.min(w / o.w, h / o.h);
    if (!best || s > best.s * 1.02) best = { s, t };
  }
  office = arrange(best.t);
  drawGround(office);
  scene.width = office.w;
  scene.height = office.h;

  const seats = new Map(office.rooms.flatMap((r) => [...r.places]));
  const sessions = new Map();
  for (const b of snap.bots) for (const s of b.sessions || []) sessions.set(s.id, { s, robot: true, color: b.icon?.color || '#8b97b5', where: `bot ${b.name}` });
  for (const p of snap.projects) {
    for (const s of p.sessions || []) sessions.set(s.id, { s, color: botColor(s.started_by), where: `${p.name}, project folder` });
    for (const x of p.workspaces) for (const s of x.sessions) sessions.set(s.id, { s, color: botColor(s.started_by), where: `${p.name} / ${x.slug}` });
  }
  for (const [id, info] of sessions) {
    const seat = seats.get(id);
    let p = people.get(id);
    if (!p) {
      p = { id };
      people.set(id, p);
      // Someone a bot started comes from that bot's desk, everyone else through the entrance.
      const boss = info.s.started_by?.startsWith('bot:') && !info.robot
        && snap.bots.find((b) => b.name === info.s.started_by.slice(4))?.sessions?.find((s) => s.main);
      if (!first && !info.robot) walk(p, route(boss && seats.get(boss.id), seat, office));
    } else if (p.path?.length && (p.seat.x !== seat.x || p.seat.y !== seat.y)) p.path = null; // the room moved: sit down
    Object.assign(p, info, { seat, leaving: false });
  }
  for (const [id, p] of people) {
    if (sessions.has(id) || p.leaving) continue;
    if (p.robot || calm) { people.delete(id); continue; }
    p.leaving = true;
    // The seat may be gone from the new layout; leave from where the person sat.
    const room = office.rooms.find((r) => r.key === p.seat.room.key);
    if (!room) { people.delete(id); continue; }
    walk(p, route({ ...p.seat, room }, null, office));
  }
  hud(sessions);
  if (picked) describe(false);
  if (cam.auto) fitCamera();
}

function step(dt) {
  for (const [id, p] of people) {
    if (!p.path) { if (p.leaving) people.delete(id); else { p.x = p.seat.x; p.y = p.seat.y; } continue; }
    let go = p.speed * dt;
    while (go > 0 && p.path.length) {
      const [tx, ty] = p.path[0];
      const d = Math.hypot(tx - p.x, ty - p.y);
      p.up = ty < p.y - 0.5 && Math.abs(tx - p.x) < 1;
      if (d <= go) { p.x = tx; p.y = ty; go -= d; p.path.shift(); } else { p.x += ((tx - p.x) / d) * go; p.y += ((ty - p.y) / d) * go; go = 0; }
    }
    if (!p.path.length) p.path = null;
  }
}

// ---------- drawing a frame ----------

const HARNESS = ['#e07a4f', '#4fb3bf', '#9ccc65', '#b388eb', '#f0c14b'];
const phase = (id) => (hash(id) % 1000) / 160;

function drawPerson(p, t) {
  const { s } = p;
  const x = Math.round(p.x);
  const y = Math.round(p.y);
  const on = s.state === 'active';
  const busy = on && s.activity === 'working';
  const bob = !calm && busy && !p.path && Math.sin(t * 9 + phase(p.id)) > 0.3 ? 1 : 0;
  if (p.robot) {
    const blink = !calm && Math.sin(t * 1.3 + phase(p.id)) > 0.985;
    const eyes = !on ? '#3a3050' : blink ? '#16202e' : s.activity === 'waiting' ? '#ffcf4a' : '#7df0c8';
    const lamp = busy && !calm && Math.floor(t * 4) % 2 ? '#fff3b0' : s.activity === 'waiting' ? '#ffcf4a' : busy ? '#e0554f' : '#6b7690';
    const pal = { O: INK, M: '#c3ccdb', N: '#8f9ab0', K: '#16202e', G: eyes, L: lamp, C: p.color, Y: shade(p.color, 0.5) };
    const img = sprite(p.seat.mini ? 'mini' : 'robot', pal);
    g.drawImage(img, x - img.width / 2, y - img.height + 1 + bob);
    return;
  }
  const back = p.path ? p.up : p.seat.back;
  const img = sprite(back ? 'back' : 'person', look(p.id, p.color));
  if (p.path) {
    const hop = Math.floor(t * 8 + phase(p.id)) % 2;
    rect(g, x - 5, y, 10, 2, '#1d162844');
    g.drawImage(img, 0, 0, 12, 14, x - 6, y - 16 - hop, 12, 14);
    // One leg up, one down.
    g.drawImage(img, 0, 14, 6, 3, x - 6, y - 2 - hop, 6, 3);
    g.drawImage(img, 6, 14, 6, 3, x, y - 3 + hop, 6, 3);
    return;
  }
  const slump = s.state === 'interrupted' ? 2 : 0;
  if (!back) { // the chair's back shows behind
    rect(g, x - 7, y - 9, 14, 9, INK);
    rect(g, x - 6, y - 8, 12, 8, '#4a5a86');
  }
  g.drawImage(img, x - 6, y - 14 + bob + slump);
  if (back) {
    rect(g, x - 7, y - 1, 14, 7, INK); // low enough to show the shirt
    rect(g, x - 6, y, 12, 4, '#5f72a5');
    rect(g, x - 6, y + 4, 12, 1, '#4a5a86');
  }
}

function drawTable(t, time) {
  const w = t.ws;
  const dark = t.counter;
  const top = dark ? '#5a4a6b' : '#d9a066';
  if (w?.state === 'deleting' || w?.state === 'creating') g.globalAlpha = 0.5;
  // Empty chairs, so a table without sessions still looks like one.
  for (let k = 0; k < seatsPerSide(t) * 2; k++) {
    const front = k % 4 >= 2;
    const cx = t.x + 2 + (Math.floor(k / 4) * 2 + (k % 2)) * SEAT + SEAT / 2;
    if (t.seats[k] && !people.get(t.seats[k])?.path) continue;
    if (front) { rect(g, cx - 6, t.y + t.h + 3, 12, 8, INK); rect(g, cx - 5, t.y + t.h + 4, 10, 6, '#5f72a5'); }
  }
  rect(g, t.x + 2, t.y + t.h + 2, t.w, 4, '#1d162833');
  rect(g, t.x, t.y, t.w, t.h + 4, INK);
  rect(g, t.x + 1, t.y + 1, t.w - 2, t.h - 2, top);
  rect(g, t.x + 1, t.y + 1, t.w - 2, 1, shade(top, 0.35));
  rect(g, t.x + 1, t.y + t.h, t.w - 2, 3, shade(top, -0.35));
  // What each person has in front of them: a laptop in the harness's colour, or a coffee when idle.
  t.seats.forEach((id, k) => {
    const p = id && people.get(id);
    if (!p || p.path || p.leaving) return;
    const x = p.seat.x;
    const on = p.s.state === 'active' && p.s.activity !== 'idle';
    const lid = HARNESS[hash(p.s.harness) % HARNESS.length];
    if (p.seat.back) {
      rect(g, x - 5, t.y + 11, 10, 7, INK);
      rect(g, x - 4, t.y + 12, 8, 5, on ? '#bdeee0' : '#38465a');
      if (on) for (let l = 0; l < 2; l++) rect(g, x - 3, t.y + 13 + l * 2, 2 + ((hash(id + l) + Math.floor(time * (calm ? 0 : 5))) % 5), 1, '#3f8f86');
    } else {
      rect(g, x - 5, t.y + 2, 10, 7, INK);
      rect(g, x - 4, t.y + 3, 8, 5, on ? lid : shade(lid, -0.35));
      rect(g, x - 1, t.y + 5, 2, 1, on ? '#ffffff' : shade(lid, -0.1));
    }
    if (p.s.activity === 'idle' && p.s.state === 'active') {
      const my = p.seat.back ? t.y + 13 : t.y + 4;
      rect(g, x + 6, my, 4, 4, INK);
      rect(g, x + 7, my, 2, 3, '#ffffff');
      if (!calm) rect(g, x + 7 + (Math.floor(time * 2 + phase(id)) % 2), my - 3, 1, 2, '#ffffffaa');
    }
  });
  // PRs as sheets of paper in the middle of the table.
  const prs = Object.values(w?.prs?.repos || {}).flatMap((r) => r.prs || []);
  prs.slice(0, 4).forEach((pr, i) => {
    const px = t.x + t.w / 2 - 4 + (i - (Math.min(4, prs.length) - 1) / 2) * 6;
    const st = String(pr.state).toLowerCase();
    rect(g, px, t.y + 6, 8, 9, INK);
    rect(g, px + 1, t.y + 7, 6, 7, '#fffaf0');
    rect(g, px + 2, t.y + 8, 4, 2, st === 'merged' ? '#8560ac' : st === 'closed' ? '#c23b4b' : '#4f9a4c');
    rect(g, px + 2, t.y + 11, 4, 1, '#b9aecb');
  });
  if (w?.state === 'setting_up' || w?.state === 'creating') {
    const b = sprite('box', { O: INK, B: '#c99a5b', T: '#efe0b0', C: '#a97a43' });
    g.drawImage(b, t.x + 6, t.y + 6);
    g.drawImage(b, t.x + 18, t.y + 9);
    g.drawImage(b, t.x + 11, t.y + 0 + (calm ? 0 : Math.floor(time * 2) % 2));
  }
  if (w?.state === 'setup_failed' || w?.state === 'unreadable') {
    rect(g, t.x + t.w - 6, t.y - 8, 1, 14, INK);
    rect(g, t.x + t.w - 5, t.y - 8 + (calm ? 0 : Math.floor(time * 3) % 2), 7, 5, '#e0554f');
  }
  g.globalAlpha = 1;
}

function plate(label, cx, y, lit) {
  const w = textWidth(label) + 6;
  const x = Math.round(cx - w / 2);
  rect(g, x, y, w, 9, lit ? '#f4ecd8' : INK);
  rect(g, x + 1, y + 1, w - 2, 7, '#2f2740');
  text(g, label, x + 3, y + 2, '#f4ecd8');
}

function bubble(p, t) {
  const { s } = p;
  const x = Math.round(p.x);
  const small = p.seat.mini;
  const top = Math.round(p.y) - (p.robot ? (small ? 21 : 28) : 27);
  let sign = null;
  let bg = '#ffffff';
  let fg = INK;
  let dy = 0;
  if (s.state === 'error') { sign = 'X'; bg = '#e0554f'; fg = '#ffffff'; }
  else if (s.state === 'interrupted') { sign = 'Z'; bg = '#b9aecb'; dy = Math.round(Math.sin(t * 2)); }
  else if (s.state === 'handed_over') { sign = '>_'; bg = '#2f2740'; fg = '#7df0c8'; }
  else if (s.activity === 'waiting') { sign = '!'; if (s.started_by === 'me') { bg = '#ffcf4a'; dy = -Math.round(Math.abs(Math.sin(t * 5)) * 3); } }
  else if (s.activity === 'working' && !(p.seat.back && !p.path)) sign = 'dots'; // from behind, the screen shows it
  if (calm) dy = 0;
  if (!sign) return;
  const w = sign === 'dots' ? 11 : textWidth(sign) + 6;
  const y = top + dy;
  rect(g, x - w / 2 - 1, y + 1, w + 2, 7, INK);
  rect(g, x - w / 2, y, w, 9, INK);
  rect(g, x - w / 2, y + 1, w, 7, bg);
  rect(g, x - 1, y + 8, 3, 2, INK);
  rect(g, x, y + 8, 1, 1, bg);
  if (sign === 'dots') for (let i = 0; i < 3; i++) rect(g, x - 4 + i * 3, y + (!calm && Math.floor(t * 5 + phase(p.id)) % 3 === i ? 3 : 4), 2, 2, fg);
  else text(g, sign, x - w / 2 + 3, y + 2, fg);
}

function drawDesk(d) {
  const { x, y } = d;
  rect(g, x + 2, y + 20, 42, 3, '#1d162844');
  rect(g, x, y, 42, 22, INK);
  rect(g, x + 1, y + 1, 40, 12, '#b98a55');
  rect(g, x + 1, y + 1, 40, 1, '#dcb27c');
  rect(g, x + 1, y + 14, 40, 7, '#8a6239');
  rect(g, x + 4, y - 4, 11, 10, INK); // a monitor, from behind
  rect(g, x + 5, y - 3, 9, 7, '#8f9ab0');
  rect(g, x + 8, y + 6, 3, 3, INK);
  rect(g, x + 30, y + 4, 8, 6, INK); // the inbox
  rect(g, x + 31, y + 4, 6, 4, '#fffaf0');
  if (!d.main) { // nobody home: a robot that is switched off
    const off = sprite('robot', { O: INK, M: '#7d7888', N: '#5f5a6b', K: '#2a2536', G: '#2a2536', L: '#4a4556', C: '#5f5a6b', Y: '#5f5a6b' });
    g.drawImage(off, x + 14, y - 11);
    rect(g, x + 1, y + 1, 40, 12, '#b98a55');
  }
}

function litRoom(r) {
  const list = r.kind === 'bots' ? r.desks.flatMap((d) => d.bot.sessions || []) : r.tables.flatMap((t) => t.sessions);
  return list.some((s) => s.state === 'active' && s.activity !== 'idle');
}

function frame(t) {
  g.drawImage(ground, 0, 0);
  const things = [];
  for (const r of office.rooms) {
    // Nothing going on: the lights are down.
    if (r.kind === 'project' && r.project.available && !litRoom(r)) rect(g, r.x + 4, r.y + WALL, r.w - 8, r.h - WALL - 4, '#1d162866');
    for (const x of r.tables || []) things.push([x.y + x.h, () => drawTable(x, t)]);
    for (const d of r.desks || []) things.push([d.y + 12, () => drawDesk(d)]);
  }
  for (const p of people.values()) things.push([p.y, () => drawPerson(p, t)]);
  things.sort((a, b) => a[0] - b[0]).forEach((x) => x[1]());
  for (const r of office.rooms) {
    for (const x of r.tables || []) plate(fit(x.label, x.w + 12), x.x + x.w / 2, x.y + x.h + 18, picked?.kind === 'table' && picked.id === x.key);
    for (const d of r.desks || []) plate(fit(d.label, 48), d.x + 21, d.y + 24, picked?.kind === 'bot' && picked.id === d.key);
  }
  for (const p of people.values()) if (!p.leaving) bubble(p, t);
  for (const [id, n] of said) {
    const p = people.get(id);
    if (!p || n.until < t) { said.delete(id); continue; }
    const s = fit(n.text, 110);
    plate(s, Math.max(textWidth(s) / 2 + 6, Math.min(office.w - textWidth(s) / 2 - 6, p.x)), Math.round(p.y) - 38, true);
  }
  const who = picked?.kind === 'person' && people.get(picked.id);
  if (who) { const y = Math.round(who.y) + 7; const x = Math.round(who.x); rect(g, x - 9, y, 5, 1, '#ffcf4a'); rect(g, x + 4, y, 5, 1, '#ffcf4a'); rect(g, x - 9, y - 3, 1, 3, '#ffcf4a'); rect(g, x + 8, y - 3, 1, 3, '#ffcf4a'); }
}

// ---------- camera and pointer ----------

const dpr = () => Math.max(1, Math.round(devicePixelRatio));
function fitCamera() {
  const w = innerWidth * dpr();
  const h = innerHeight * dpr();
  cam.zoom = Math.max(dpr(), Math.min(6 * dpr(), Math.floor(Math.min(w / office.w, h / office.h))));
  cam.x = office.w / 2;
  cam.y = office.h / 2;
}
const toWorld = (e) => ({
  x: (e.clientX * dpr() - canvas.width / 2) / cam.zoom + cam.x,
  y: (e.clientY * dpr() - canvas.height / 2) / cam.zoom + cam.y,
});

function at({ x, y }) {
  const inside = (l, t, w, h) => x >= l && x < l + w && y >= t && y < t + h;
  for (const p of [...people.values()].sort((a, b) => b.y - a.y)) {
    if (!p.leaving && inside(p.x - 7, p.y - 17, 14, 20)) return { kind: 'person', id: p.id };
  }
  for (const r of office?.rooms || []) {
    for (const t of r.tables || []) if (inside(t.x, t.y, t.w, t.h + 28)) return { kind: 'table', id: t.key };
    for (const d of r.desks || []) if (inside(d.x, d.y - 12, 42, 46)) return { kind: 'bot', id: d.key };
  }
  return null;
}

let drag = null;
canvas.addEventListener('pointerdown', (e) => { drag = { x: e.clientX, y: e.clientY, cx: cam.x, cy: cam.y, moved: false }; canvas.setPointerCapture(e.pointerId); });
canvas.addEventListener('pointermove', (e) => {
  if (!office) return;
  if (!drag) { canvas.classList.toggle('hit', !!at(toWorld(e))); return; }
  if (Math.hypot(e.clientX - drag.x, e.clientY - drag.y) > 4) drag.moved = true;
  if (!drag.moved) return;
  canvas.classList.add('drag');
  cam.auto = false;
  cam.x = drag.cx - ((e.clientX - drag.x) * dpr()) / cam.zoom;
  cam.y = drag.cy - ((e.clientY - drag.y) * dpr()) / cam.zoom;
});
canvas.addEventListener('pointerup', (e) => {
  if (drag && !drag.moved && office) pick(at(toWorld(e)));
  drag = null;
  canvas.classList.remove('drag');
});
canvas.addEventListener('pointercancel', () => { drag = null; canvas.classList.remove('drag'); });
let wheel = 0;
canvas.addEventListener('wheel', (e) => {
  e.preventDefault();
  if (!office) return;
  wheel += e.deltaY;
  if (Math.abs(wheel) < 40) return;
  const before = toWorld(e);
  cam.zoom = Math.max(1, Math.min(10 * dpr(), cam.zoom - Math.sign(wheel)));
  wheel = 0;
  const after = toWorld(e);
  cam.x += before.x - after.x;
  cam.y += before.y - after.y;
  cam.auto = false;
}, { passive: false });
addEventListener('resize', () => { if (snap) update(snap); });
addEventListener('keydown', (e) => {
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === 'Escape') pick(null);
  if (e.key === '0' && office) { cam.auto = true; fitCamera(); }
  if (e.key === 'n') nextNeed();
});

// ---------- HUD and dialogue ----------

let needs = [];
let turn = 0;
function nextNeed() {
  if (!needs.length) return;
  const id = needs[turn++ % needs.length];
  const p = people.get(id);
  if (!cam.auto) { cam.x = p.x; cam.y = p.y; }
  pick({ kind: 'person', id });
}
function hud(sessions) {
  needs = [...sessions.values()].filter((x) => x.s.started_by === 'me' && x.s.activity === 'waiting').map((x) => x.s.id);
  const tables = snap.projects.reduce((n, p) => n + p.workspaces.length, 0);
  const n = (k, one) => `${k} ${one}${k === 1 ? '' : 's'}`;
  const busy = [...sessions.values()].filter((x) => x.s.activity === 'working').length;
  $('counts').textContent = [n(snap.bots.length, 'bot'), n(snap.projects.length, 'room'), n(tables, 'table'), `${busy} of ${sessions.size} working`].join(' · ');
  $('needs').hidden = !needs.length;
  $('needs').textContent = `! ${needs.length} need${needs.length === 1 ? 's' : ''} you`;
  canvas.setAttribute('aria-label', `The office: ${$('counts').textContent}`);
}

function pick(x) {
  picked = x;
  $('talk').hidden = !x;
  if (x) describe(true);
}

let typing = 0;
// `fresh` when it was just picked; on a new snapshot only the facts change.
function describe(fresh) {
  const body = document.querySelector('#talk .body');
  const face = $('face').getContext('2d');
  const add = (tag, cls, s) => { const e = document.createElement(tag); e.className = cls; e.textContent = s; body.append(e); return e; };
  const old = fresh ? null : body.querySelector('.say');
  const paint = (img) => { face.clearRect(0, 0, 24, 28); if (img) face.drawImage(img, Math.floor((24 - img.width) / 2), Math.floor((28 - img.height) / 2)); };
  const robot = (c) => sprite('robot', { O: INK, M: '#c3ccdb', N: '#8f9ab0', K: '#16202e', G: '#7df0c8', L: '#e0554f', C: c, Y: shade(c, 0.5) });
  if (picked.kind === 'person') {
    const p = people.get(picked.id);
    if (!p || p.leaving) { pick(null); return; }
    const { s } = p;
    body.replaceChildren();
    paint(p.robot ? robot(p.color) : sprite('person', look(p.id, p.color)));
    add('h2', '', `${s.handle} · ${p.where}`);
    add('div', 'facts', [s.state === 'active' ? s.activity : s.state.replace('_', ' '), s.harness, s.model?.name || s.model?.id, `started by ${s.started_by}`].filter(Boolean).join(' · '));
    if (s.request) {
      const r = s.request;
      add('div', 'ask', r.method === 'session/request_permission' ? `May I? ${r.params?.toolCall?.title || 'a tool call'}` : r.params?.message || 'I have a question.');
    }
    if (old) { body.append(old); return; }
    const say = add('div', 'say', '…');
    const mine = ++typing;
    fetch(`/read?id=${encodeURIComponent(s.id)}`).then((r) => r.json()).then((r) => {
      const full = r.text || (r.error ? `(${r.error})` : '(has not said anything yet)');
      let i = calm ? full.length : 0;
      const tick = () => { if (mine !== typing) return; i += 3; say.textContent = full.slice(0, i); if (i < full.length) setTimeout(tick, 16); };
      tick();
    }).catch(() => { say.textContent = '(the office server is not reachable)'; });
    return;
  }
  typing++;
  body.replaceChildren();
  const x = office.rooms.flatMap((r) => (r.tables || []).map((t) => ({ ...t, r })).concat(r.desks || [])).find((y) => y.key === picked.id);
  if (!x) { pick(null); return; }
  if (picked.kind === 'bot') {
    paint(robot(x.bot.icon?.color || '#8b97b5'));
    add('h2', '', `bot ${x.label}`);
    const st = x.bot.status !== 'ok' ? x.bot.reason || x.bot.status : x.main ? 'at its desk' : `switched off: dk bot start ${x.label}`;
    add('div', 'facts', [st, x.bot.path].join(' · '));
    return;
  }
  paint(sprite('box', { O: INK, B: '#c99a5b', T: '#efe0b0', C: '#a97a43' }));
  add('h2', '', `${x.r.name} / ${x.counter ? 'project folder' : x.ws.slug}`);
  if (x.counter) { add('div', 'facts', x.r.project.path); return; }
  if (x.ws.title && x.ws.title !== x.ws.slug) add('div', '', x.ws.title);
  add('div', 'facts', [String(x.ws.state).replace('_', ' '), `created by ${x.ws.created_by}`, `${x.sessions.length} at the table`, Object.keys(x.ws.repos || {}).join(', ')].filter(Boolean).join(' · '));
}
$('bye').onclick = () => pick(null);
$('needs').onclick = nextNeed;
$('help').onclick = () => { $('legend').hidden = !$('legend').hidden; };

// ---------- the stream and the loop ----------

const events = new EventSource('/events');
events.onmessage = (e) => {
  const m = JSON.parse(e.data);
  if (m.type === 'snapshot') { $('down').hidden = true; update(m.snapshot); }
  else if (m.type === 'down') { $('down').hidden = false; $('down').textContent = m.message; }
  else if (m.type === 'event' && m.event.event === 'notify' && m.event.session) {
    said.set(m.event.session.id, { text: String(m.event.data?.text || ''), until: performance.now() / 1000 + 10 });
  }
};
events.onerror = () => { $('down').hidden = false; $('down').textContent = 'the office server is not reachable'; };

let last = 0;
function loop(ms) {
  requestAnimationFrame(loop);
  if (!office || ms - last < 33) return; // 30 frames a second are plenty for this
  step(Math.min(0.1, (ms - last) / 1000));
  last = ms;
  frame(ms / 1000);
  const w = Math.round(innerWidth * dpr());
  const h = Math.round(innerHeight * dpr());
  if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
  screen.imageSmoothingEnabled = false;
  const ox = Math.round(w / 2 - cam.x * cam.zoom);
  const oy = Math.round(h / 2 - cam.y * cam.zoom);
  screen.setTransform(cam.zoom, 0, 0, cam.zoom, ox, oy);
  screen.fillStyle = screen.createPattern(grass, 'repeat');
  screen.fillRect(-ox / cam.zoom, -oy / cam.zoom, w / cam.zoom, h / cam.zoom);
  screen.drawImage(scene, 0, 0);
  screen.setTransform(1, 0, 0, 1, 0, 0);
}
requestAnimationFrame(loop);
