// Draws the Basalt Desktop app icon ("Lighter hexes") and writes everything electron-builder needs into app/build:
//   icon.svg   the master, a 1024 canvas with the art in the 824 px rounded square of Apple's icon grid
//   icon.png   1024 px
//   icon.icns  macOS, from the master (grid margin and shadow included)
//   icon.ico   Windows, the tile cropped to the canvas, 16 to 256 px
//   icons/N.png  Linux, the same crop at each size
// Run it with `node tools/icons.mjs` from the repo root; `npm run dist:*` runs it first. Needs the app's dev
// dependencies (@resvg/resvg-js).
import { mkdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "app");
const { Resvg } = createRequire(path.join(root, "package.json"))("@resvg/resvg-js");
const out = path.join(root, "build");
mkdirSync(path.join(out, "icons"), { recursive: true });

// the rounded square of Apple's grid: 824 px inside the 1024 canvas
const SQ = "M512 100C780 100 924 100 924 368V656C924 924 780 924 512 924S100 924 100 656V368C100 100 244 100 512 100Z";
const HEX = [[47.59, 23.9], [39.79, 37.4], [24.21, 37.4], [16.41, 23.9], [24.21, 10.4], [39.79, 10.4], [32, 23.9]];
const hexPts = ([x, y]) => [[0, 0], [7.01, 4.05], [7.01, 12.15], [0, 16.2], [-7.02, 12.15], [-7.02, 4.05]].map(([dx, dy]) => `${(x + dx).toFixed(2)},${(y + dy).toFixed(2)}`).join(" ");
// the outer hexes in the mark's order: right, bottom right, bottom left, left, top left, top right; the centre is the ember
const FILLS = ["#59656f", "#47525c", "#59656f", "#47525c", "#6e7a85", "#59656f"];
const polys = HEX.map((h, k) => `<polygon points="${hexPts(h)}" fill="${k === 6 ? "url(#ember)" : FILLS[k]}"/>`).join("");
const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
<defs>
<linearGradient id="ember" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#FFC566"/><stop offset=".55" stop-color="#F2662B"/><stop offset="1" stop-color="#C9461C"/></linearGradient>
<linearGradient id="ground" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#171c21"/><stop offset="1" stop-color="#0e1114"/></linearGradient>
</defs>
<path d="${SQ}" transform="translate(0 12)" fill="rgba(0,0,0,.3)"/>
<path d="${SQ}" fill="url(#ground)"/>
<g transform="translate(102.4 102.4) scale(12.8)">${polys}</g>
<path d="${SQ}" fill="none" stroke="rgba(255,255,255,.08)" stroke-width="3"/>
</svg>
`;
writeFileSync(path.join(out, "icon.svg"), svg);

const png = (size, crop) => {
  const src = crop ? svg.replace('viewBox="0 0 1024 1024"', 'viewBox="92 92 840 840"') : svg;
  return new Resvg(src, { fitTo: { mode: "width", value: size } }).render().asPng();
};
writeFileSync(path.join(out, "icon.png"), png(1024, false));

// macOS: an icns is a list of typed PNGs
const icns = [["icp4", 16], ["icp5", 32], ["ic11", 32], ["ic12", 64], ["ic07", 128], ["ic13", 256], ["ic08", 256], ["ic14", 512], ["ic09", 512], ["ic10", 1024]].map(([t, s]) => {
  const data = png(s, false);
  const head = Buffer.alloc(8);
  head.write(t, 0, "ascii");
  head.writeUInt32BE(data.length + 8, 4);
  return Buffer.concat([head, data]);
});
const body = Buffer.concat(icns);
const top = Buffer.alloc(8);
top.write("icns", 0, "ascii");
top.writeUInt32BE(body.length + 8, 4);
writeFileSync(path.join(out, "icon.icns"), Buffer.concat([top, body]));

// Windows: an ico holding PNG images (size 0 stands for 256)
const sizes = [256, 128, 64, 48, 32, 16];
const imgs = sizes.map((s) => png(s, true));
const dir = Buffer.alloc(6 + 16 * sizes.length);
dir.writeUInt16LE(1, 2);
dir.writeUInt16LE(sizes.length, 4);
let offset = dir.length;
sizes.forEach((s, i) => {
  const e = 6 + 16 * i;
  dir[e] = s === 256 ? 0 : s;
  dir[e + 1] = s === 256 ? 0 : s;
  dir.writeUInt16LE(1, e + 4);
  dir.writeUInt16LE(32, e + 6);
  dir.writeUInt32LE(imgs[i].length, e + 8);
  dir.writeUInt32LE(offset, e + 12);
  offset += imgs[i].length;
});
writeFileSync(path.join(out, "icon.ico"), Buffer.concat([dir, ...imgs]));

// Linux: one PNG per size
for (const s of [16, 24, 32, 48, 64, 128, 256, 512, 1024]) writeFileSync(path.join(out, "icons", `${s}x${s}.png`), png(s, true));
console.log("icons written to app/build");
