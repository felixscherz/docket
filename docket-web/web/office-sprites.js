// The office's pixel art (docs/specs/office.md) as text: one character per pixel, `.` is transparent, the rest look up a palette.
export const INK = '#1d1628';

const PERSON = `
...OOOOOO...
..OHHHHHHO..
.OHHHHHHHHO.
.OHHHHHHHHO.
.OHHSSSSHHO.
.OHSSSSSSHO.
.OSSESSESSO.
.OSSESSESSO.
..OSSSSSSO..
..OOCSSCOO..
.OCCCTTCCCO.
.OCCCTTCCCO.
.OSCCTTCCSO.
..OCCCCCCO..
..OPPPPPPO..
..OPPOOPPO..
..OBBOOBBO..`;
const BACK = `
...OOOOOO...
..OHHHHHHO..
.OHHHHHHHHO.
.OHHHHHHHHO.
.OHHHHHHHHO.
.OHHHHHHHHO.
.OHHHHHHHHO.
.OHHHHHHHHO.
..OHHHHHHO..
..OOCCCCOO..
.OCCCCCCCCO.
.OCCCCCCCCO.
.OSCCCCCCSO.
..OCCCCCCO..
..OPPPPPPO..
..OPPOOPPO..
..OBBOOBBO..`;
const ROBOT = `
......OO......
.....OLLO.....
......OO......
..OOOOOOOOOO..
.OMMMMMMMMMMO.
.OMKKKKKKKKMO.
OOMKKGKKGKKMOO
OOMKKGKKGKKMOO
.OMKKKKKKKKMO.
.ONNNNNNNNNNO.
..OOOOOOOOOO..
..OCCCCCCCCO..
.OOCCYYCCCCOO.
.OMCCYYCCCCMO.
.OOCCCCCCCCOO.
...ONNOONNO...
...OOO..OOO...`;
const MINI = `
....OO....
.OOOOOOOO.
.OMMMMMMO.
.OKGKKGKO.
.OKKKKKKO.
.OOOOOOOO.
..OCCCCO..
.OMCCCCMO.
..OCCCCO..
..OO..OO..`;
const PLANT = `
...G..G...
.G.GG.GG..
.GGGLGGLG.
..GLGGLGG.
.GGGGLGGG.
...GGGGG..
....GG....
..OOOOOO..
..ORRRRO..
..ORRRRO..
...OOOO...`;
const TREE = `
.....GGGGG......
...GGGLLGGGG....
..GGLLLLGGGGG...
.GGLLLGGGGGGGG..
.GGLLGGGGLGGGD..
GGGGGGGGLLGGGDD.
GGGGLGGGGGGGGDD.
GGGLLGGGGGGGDDD.
.GGGGGGGGGGDDD..
.DGGGGGGDDDDDD..
..DDDDDDDDDDD...
....DDWWDD......
......WW........
......WW........
.....WWWW.......`;
const BOX = `
OOOOOOOOOO
OBBBTTBBBO
OBBBTTBBBO
OOOOOOOOOO
OCCCCCCCCO
OCCCCCCCCO
OOOOOOOOOO`;

const rows = (s) => s.trim().split('\n');
export const SHAPES = { person: rows(PERSON), back: rows(BACK), robot: rows(ROBOT), mini: rows(MINI), plant: rows(PLANT), tree: rows(TREE), box: rows(BOX) };

export const hash = (s) => { let h = 2166136261; for (const c of String(s)) h = Math.imul(h ^ c.charCodeAt(0), 16777619); return h >>> 0; };
// Lighter (f > 0) or darker (f < 0).
export function shade(hex, f) {
  const t = f > 0 ? 255 : 0;
  return `#${[1, 3, 5].map((i) => { const c = parseInt(hex.slice(i, i + 2), 16); return Math.round(c + (t - c) * Math.abs(f)).toString(16).padStart(2, '0'); }).join('')}`;
}

const SKIN = ['#f6d3b1', '#e8b48a', '#c98d62', '#9c6440', '#6f4530'];
const HAIR = ['#2b2130', '#5b3a29', '#8d5a2b', '#d9a441', '#b5482f', '#8a8794', '#3d4f7a'];
const PANTS = ['#3b4a6b', '#4a4152', '#5b4a3a', '#2f5150'];

// What a session looks like: always the same for one ID. The shirt says who started it.
export function look(id, shirt) {
  const h = hash(id);
  return { H: HAIR[h % 7], S: SKIN[(h >>> 4) % 5], P: PANTS[(h >>> 8) % 4], C: shirt || '#ece6da', T: shirt ? shirt : '#c23b4b',
    E: INK, B: '#2a2233', O: INK, style: (h >>> 12) % 4 };
}

const cache = new Map();
// A sprite as a canvas. `style` changes a person's hair: 0 as drawn, 1 long, 2 short, 3 a bun.
export function sprite(name, pal) {
  const key = name + JSON.stringify(pal);
  let c = cache.get(key);
  if (c) return c;
  let shape = SHAPES[name];
  if (name === 'person' || name === 'back') {
    shape = shape.slice();
    const set = (y, v) => { shape[y] = v; };
    if (pal.style === 1) {
      const face = name === 'person';
      if (face) { set(6, 'OHSESSSSESHO'); set(7, 'OHSESSSSESHO'); }
      set(8, face ? 'OHHSSSSSSHHO' : 'OHHHHHHHHHHO');
      set(9, face ? '.OHCCSSCCHO.' : '.OHHHHHHHHO.');
    }
    if (pal.style === 2 && name === 'person') { set(4, '.OHSSSSSSHO.'); set(5, '.OSSSSSSSSO.'); }
    if (pal.style === 3) { set(0, '....OHHO....'); set(1, '..OOHHHHOO..'); }
  }
  c = document.createElement('canvas');
  c.width = Math.max(...shape.map((r) => r.length));
  c.height = shape.length;
  const g = c.getContext('2d');
  shape.forEach((r, y) => [...r].forEach((ch, x) => { if (pal[ch]) { g.fillStyle = pal[ch]; g.fillRect(x, y, 1, 1); } }));
  cache.set(key, c);
  if (cache.size > 2000) cache.delete(cache.keys().next().value);
  return c;
}

// A 3x5 font, capitals only; M, N and W are wider.
const F = {
  A: '010101111101101', B: '110101110101110', C: '011100100100011', D: '110101101101110', E: '111100110100111', F: '111100110100100',
  G: '011100101101011', H: '101101111101101', I: '111010010010111', J: '001001001101010', K: '101101110101101', L: '100100100100111',
  O: '010101101101010', P: '110101110100100', Q: '010101101110011', R: '110101110101101', S: '011100010001110', T: '111010010010010',
  U: '101101101101111', V: '101101101101010', X: '101101010101101', Y: '101101010010010', Z: '111001010100111',
  M: '1000111011101011000110001', N: '10011101101110011001', W: '1000110001101011101110001',
  0: '111101101101111', 1: '010110010010111', 2: '110001010100111', 3: '110001010001110', 4: '101101111001001', 5: '111100110001110',
  6: '011100111101111', 7: '111001010010010', 8: '111101111101111', 9: '111101111001110',
  '-': '000000111000000', _: '000000000000111', '.': '00001', '/': '001001010100100', ':': '01010', '!': '11101', '?': '110001010000010',
  '>': '100010001010100', '+': '000010111010000', '#': '101111101111101', ' ': '0000000000', '…': '0000000000000000000010101',
};
const glyph = (c) => F[c] || F['?'];
export const textWidth = (s) => [...s.toUpperCase()].reduce((w, c) => w + glyph(c).length / 5 + 1, -1);
export function fit(s, w) {
  if (textWidth(s) <= w) return s;
  while (s && textWidth(`${s}…`) > w) s = s.slice(0, -1);
  return `${s}…`;
}
export function text(g, s, x, y, color) {
  g.fillStyle = color;
  x = Math.round(x);
  for (const c of s.toUpperCase()) {
    const b = glyph(c);
    const w = b.length / 5;
    for (let i = 0; i < b.length; i++) if (b[i] === '1') g.fillRect(x + (i % w), Math.round(y) + Math.floor(i / w), 1, 1);
    x += w + 1;
  }
}
