// Draws the frames of the pixel Salty for the desktop: desktop/assets/salty/frames.png and frames.json.
// The drawings are Cobble by DumiFlex (MIT), https://github.com/DumiFlex/pixel-mascots at the commit below, unchanged:
// his own code paints every frame, also the ones that glide in and out of an animation.
//
//   git clone https://github.com/DumiFlex/pixel-mascots && git -C pixel-mascots checkout 66d52d56
//   node tools/salty/frames.mjs pixel-mascots/mascots/cobble/art.js
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import vm from 'node:vm';
import { crc32, deflateSync } from 'node:zlib';

const ART = '1576ce8c4a47bce207b80d907f3d30db097b94e94ee4575f89f3d5e80d2047e6';
const source = readFileSync(process.argv[2]);
if (createHash('sha256').update(source).digest('hex') !== ART) throw new Error('This is not the art.js of the pinned commit');

// [animation, a point to leave it every so many frames (0: only at its end), name, direction]
const LOOPS = [['idle', 12], ['walk', 6, 'walk-right', 1], ['walk', 6, 'walk-left', -1], ['think', 12], ['ponder', 12], ['load', 12],
  ['charge', 12], ['read', 12], ['search', 12], ['scribe', 12], ['cast', 12], ['wave', 12], ['ask', 12], ['cold', 16], ['sleep', 0],
  ['peek', 12], ['drag', 0], ['fall', 0], ['sway', 12], ['dizzy', 12]];
const ONCE = [['hello', 12], ['hattoss', 12], ['yawn', 12], ['stretch', 12], ['hearts', 12], ['relight', 12], ['firefly', 12],
  ['bow', 12], ['leap', 0], ['land', 0]];

const render = `(() => {
  const plain = { shadow: false, outfit: 'plain', alone: 1 }, frames = [], seen = new Map(), clips = {};
  const keep = d => { const s = d.map(c => c && c.length === 7 ? c.slice(1) : '').join(); if (!seen.has(s)) { seen.set(s, frames.length); frames.push(s); } return seen.get(s); };
  const blend = (from, P, t) => { for (const k in REST) P[k] = lerp(from[k], P[k], ease(t)); return P; };
  const leave = (id, f, o) => { const from = poseAt(id, f, o), rest = around(from, o); return [0, 1, 2, 3, 4].map(i => {
    const d = render(blend(from, poseAt('idle', i, { ...plain }), (i + 1) / 6), { ...plain, steady: true }), k = (5 - i) / 6;
    pieces(d, rest[0], k, true); pieces(d, rest[1], k); return keep(d); }); };
  for (const [id, exit, name = id, dir] of LOOPS) {
    const o = { ...plain, dir, cycles: 1e6 }, steady = { ...o, steady: true }, base = A[id].item ? PULL : 0, len = A[id].len, c = { fps: fpsOf(id), exit, enter: [], body: [], leave: [] };
    for (let f = 0; f < (base || 6); f++) { const P = poseAt(id, f, o); if (f < 5 && id !== 'fall') blend(poseAt('idle', 0, { ...plain }), P, (f + 1) / 6); c.enter.push(keep(render(P, o))); }
    for (let f = 0; f < len; f++) c.body.push(keep(render(poseAt(id, base + f, steady), steady)));
    c.start = base ? 0 : 6; // the body goes on where the entrance ends
    if (exit) for (let f = 0; f < len; f += exit) c.leave.push(leave(id, base + f, steady));
    clips[name] = c;
  }
  for (const [id, exit] of ONCE) {
    const o = { ...plain }, c = { fps: fpsOf(id), once: true, exit, enter: [], body: [], leave: [], start: 0 };
    for (let f = 0; f < total(id); f++) c.body.push(keep(draw(id, f, { ...o })));
    if (exit) for (let f = 0; f < total(id) - 4; f += exit) c.leave.push(leave(id, f, o));
    clips[id] = c;
  }
  // standing with the eyes on something: two frames on the way there, then the look, then the same with the eyes shut
  const look = (x, y, k, f) => keep(draw('idle', f, { ...plain, steady: true, gaze: { k, x, y } }));
  const looks = [];
  for (const y of [-1, 0, 1]) for (const x of [-1, 0, 1]) if (x || y) looks.push([look(x, y, .35, 0), look(x, y, .7, 0), look(x, y, 1, 0), look(x, y, 1, 30)]);
    else { const P = poseAt('idle', 0, { ...plain, steady: true }); P.eye = 'shut'; const i = clips.idle.body[0]; looks.push([i, i, i, keep(render(P, { ...plain, steady: true }))]); }
  return JSON.stringify({ frames, clips, looks, width: W, height: H });
})()`;
const context = vm.createContext({ LOOPS, ONCE });
const { frames, clips, looks, width, height } = JSON.parse(vm.runInContext(`${source}\n;${render}`, context));

// cut every frame to its pixels and pack them in rows, the tall ones first
const cut = frames.map(frame => {
  const px = frame.split(','), on = px.flatMap((c, i) => (c ? [i] : [])), xs = on.map(i => i % width), ys = on.map(i => Math.floor(i / width));
  const [x, y] = [Math.min(...xs), Math.min(...ys)];
  return { px, x, y, w: Math.max(...xs) - x + 1, h: Math.max(...ys) - y + 1 };
});
const sheet = 1000;
let left = 0, top = 0, row = 0;
const place = [];
for (const i of cut.map((_, i) => i).sort((a, b) => cut[b].h - cut[a].h || a - b)) {
  const { w, h } = cut[i];
  if (left + w > sheet) [left, top, row] = [0, top + row, 0];
  place[i] = [left, top];
  left += w;
  row = Math.max(row, h);
}
const tall = top + row, stride = sheet * 4 + 1, raw = Buffer.alloc(stride * tall);
cut.forEach(({ px, x, y, w, h }, i) => {
  for (let v = 0; v < h; v++) for (let u = 0; u < w; u++) {
    const c = px[(y + v) * width + x + u];
    if (c) raw.writeUInt32BE(parseInt(c, 16) * 256 + 255, (place[i][1] + v) * stride + 1 + (place[i][0] + u) * 4);
  }
});
const chunk = (type, data) => {
  const body = Buffer.concat([Buffer.from(type), data]), size = Buffer.alloc(4), sum = Buffer.alloc(4);
  size.writeUInt32BE(data.length);
  sum.writeUInt32BE(crc32(body));
  return Buffer.concat([size, body, sum]);
};
const head = Buffer.alloc(13);
head.writeUInt32BE(sheet);
head.writeUInt32BE(tall, 4);
head.set([8, 6], 8);
const png = Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), chunk('IHDR', head), chunk('IDAT', deflateSync(raw, { level: 9 })), chunk('IEND', Buffer.alloc(0))]);

const out = new URL('../../desktop/assets/salty/', import.meta.url);
mkdirSync(out, { recursive: true });
writeFileSync(new URL('frames.png', out), png);
// a frame: where it is in the picture, its size, and where it goes on the 100 x 80 grid he is drawn on
const table = { frames: cut.map(({ x, y, w, h }, i) => [...place[i], w, h, x, y]), looks, clips };
writeFileSync(new URL('frames.json', out), JSON.stringify(table) + '\n');
console.log(`${frames.length} frames, ${sheet} x ${tall}, ${png.length} bytes`);
