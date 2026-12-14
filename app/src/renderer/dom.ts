// Small helpers the views share: escaping, number formats, icons and element lookup.

const ESC: Record<string, string> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
export const esc = (s: unknown): string => String(s ?? "").replace(/[&<>"']/g, (c) => ESC[c]);

export const num = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);
export const pos = (v: unknown): v is number => num(v) && v > 0;

export function $(sel: string, root: ParentNode = document): HTMLElement {
  const el = root.querySelector<HTMLElement>(sel);
  if (!el) throw new Error(`no element ${sel}`);
  return el;
}

export function html(el: Element, markup: string): void {
  if (el.innerHTML !== markup) el.innerHTML = markup;
}

/** 1234567 as "1,234,567". */
export const fmt = (n: number): string => Math.round(n).toLocaleString("en-US");

/** A rate or count in at most four characters of figures: 445, 32.7K, 1.05M. */
export function short(n: number): string {
  if (n < 1000) return Number.isInteger(n) || n >= 100 ? Math.round(n).toString() : n.toFixed(n < 10 ? 1 : 0);
  if (n < 1e6) return `${(n / 1e3).toFixed(n < 1e4 ? 2 : n < 1e5 ? 1 : 0)}K`;
  return `${(n / 1e6).toFixed(2)}M`;
}

/** A hero figure: the decimal point gets a narrow cell, not a whole monospace column. */
export const hero = (text: string): string => esc(text).replace(".", '<span class="pt">.</span>');

export const gib = (bytes: number, d = 1): string => (bytes / 1024 ** 3).toFixed(d);
/** A file or disk size in decimal units, as Hugging Face and file managers show it: 34.4 GB, 1.21 TB. */
export const size = (bytes: number): string => (bytes >= 1e12 ? `${(bytes / 1e12).toFixed(2)} TB` : bytes >= 1e9 ? `${(bytes / 1e9).toFixed(bytes < 1e11 ? 1 : 0)} GB` : `${Math.max(0.1, bytes / 1e6).toFixed(bytes < 1e7 ? 1 : 0)} MB`);
export const gb = (mib: number): string => size(mib * 1048576);

/** A long path cut in the middle so both ends stay readable. */
export function midCut(s: string, max: number): string {
  if (s.length <= max) return s;
  const keep = max - 3, head = Math.ceil(keep * 0.4);
  return `${s.slice(0, head)}...${s.slice(s.length - (keep - head))}`;
}

export function clock(t = new Date()): string {
  return t.toTimeString().slice(0, 8);
}

export function ago(sec: number): string {
  const d = new Date(sec * 1000), now = new Date();
  const hm = d.toTimeString().slice(0, 5);
  if (d.toDateString() === now.toDateString()) return `today ${hm}`;
  const y = new Date(now.getTime() - 86400000);
  if (d.toDateString() === y.toDateString()) return `yesterday ${hm}`;
  return `${d.toLocaleDateString("en-US", { month: "short", day: "numeric" })} ${hm}`;
}

/** The app's icons: 24-unit strokes, as the design draws them. */
const P = {
  plus: '<path d="M12 5v14M5 12h14"/>',
  plusc: '<circle cx="12" cy="12" r="8.5"/><path d="M12 8v8M8 12h8"/>',
  side: '<rect x="3.5" y="5" width="17" height="14" rx="2"/><path d="M9.5 5v14"/>',
  x: '<path d="M6 6l12 12M18 6 6 18"/>',
  chev: '<path d="M9 6l6 6-6 6"/>',
  back: '<path d="M15 6l-6 6 6 6"/>',
  up: '<path d="M12 19V5M6 11l6-6 6 6"/>',
  stop: '<rect x="7" y="7" width="10" height="10" rx="1.5"/>',
  folder: '<path d="M3 7.5A1.5 1.5 0 0 1 4.5 6H9l2 2h8.5A1.5 1.5 0 0 1 21 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z"/>',
  branch: '<circle cx="6" cy="5.5" r="2"/><circle cx="6" cy="18.5" r="2"/><circle cx="18" cy="7.5" r="2"/><path d="M6 7.5v9M18 9.5v.5a5 5 0 0 1-5 5H8.5"/>',
  clip: '<path d="M20 11.5l-8 8a5 5 0 0 1-7-7l8.5-8.5a3.3 3.3 0 0 1 4.7 4.7L9.7 17.2a1.7 1.7 0 0 1-2.4-2.4l7.6-7.6"/>',
  search: '<circle cx="11" cy="11" r="6"/><path d="M20 20l-4.5-4.5"/>',
  file: '<path d="M6.5 3h7.5l4 4v13.5a.5.5 0 0 1-.5.5h-11a.5.5 0 0 1-.5-.5v-17a.5.5 0 0 1 .5-.5z"/><path d="M14 3v4h4"/>',
  edit: '<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="M13.5 6.5l4 4"/>',
  run: '<path d="M5 7l5 5-5 5M12.5 17H19"/>',
  hand: '<path d="M12 3l7 3v5c0 4.5-3 8.5-7 10-4-1.5-7-5.5-7-10V6z"/>',
  bolt: '<path d="M13 3L5 13.5h6L10 21l8-10.5h-6z"/>',
  server: '<rect x="4" y="4" width="16" height="7" rx="1.5"/><rect x="4" y="13" width="16" height="7" rx="1.5"/><path d="M8 7.5h.01M8 16.5h.01"/>',
  laptop: '<rect x="5" y="5" width="14" height="10" rx="1.5"/><path d="M3 19h18"/>',
  cube: '<path d="M12 3l8 4.5v9L12 21l-8-4.5v-9z"/><path d="M4 7.5l8 4.5 8-4.5M12 12v9"/>',
  dl: '<path d="M12 4v11M7 10l5 5 5-5M5 20h14"/>',
  home: '<path d="M4 11l8-6.5 8 6.5V19a1 1 0 0 1-1 1h-4.5v-5.5h-5V20H5a1 1 0 0 1-1-1z"/>',
  disk: '<rect x="3.5" y="13" width="17" height="6" rx="1.5"/><path d="M5.5 13l2.5-7.5h8l2.5 7.5M16.5 16h.01"/>',
  fplus: '<path d="M3 7.5A1.5 1.5 0 0 1 4.5 6H9l2 2h8.5A1.5 1.5 0 0 1 21 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5zM12 11v5M9.5 13.5h5"/>',
  sliders: '<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>',
  gauge: '<path d="M4.5 17a8.5 8.5 0 1 1 15 0"/><path d="M12 13l4-4"/>',
  gear: '<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>',
  check: '<path d="M5 12.5l4.5 4.5L19 7.5"/>',
  copy: '<rect x="8.5" y="8.5" width="11" height="11" rx="2"/><path d="M15.5 8.5V6.5a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2"/>',
  redo: '<path d="M20 12a8 8 0 1 1-2.34-5.66L20 8.5"/><path d="M20 3.5v5h-5"/>',
  fork: '<circle cx="6" cy="5.5" r="2"/><circle cx="18" cy="5.5" r="2"/><circle cx="12" cy="18.5" r="2"/><path d="M6 7.5v1a3 3 0 0 0 3 3h6a3 3 0 0 0 3-3v-1M12 11.5v5"/>',
  stack: '<path d="M12 4l8 4-8 4-8-4z"/><path d="M4 12l8 4 8-4M4 16l8 4 8-4"/>',
  bulb: '<path d="M9.5 18h5M10.5 21h3"/><path d="M12 3a6 6 0 0 0-3.6 10.8c.7.5 1.1 1.3 1.1 2.1v.1h5v-.1c0-.8.4-1.6 1.1-2.1A6 6 0 0 0 12 3z"/>',
  trash: '<path d="M5 7h14M10 7V5h4v2M7 7l1 13h8l1-13"/>',
  dots: '<circle cx="6" cy="12" r="1.2" fill="currentColor"/><circle cx="12" cy="12" r="1.2" fill="currentColor"/><circle cx="18" cy="12" r="1.2" fill="currentColor"/>',
  min: '<path d="M6 12h12"/>',
  down: '<path d="M12 4v11M7 10.5l5 5 5-5M5 20h14"/>',
  pause: '<path d="M9 6v12M15 6v12"/>',
  play: '<path d="M8 5.5v13l10-6.5z"/>',
  use: '<circle cx="12" cy="12" r="8.5"/><path d="M10.25 8.75v6.5l5-3.25z"/>',
  bench: '<path d="M5 20V13M10 20V8M15 20v-5M20 20V5"/>',
  code: '<path d="M8.5 7l-5 5 5 5M15.5 7l5 5-5 5"/>',
  eye: '<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="3"/>',
  image: '<rect x="3.5" y="5" width="17" height="14" rx="2"/><circle cx="9" cy="10" r="1.5"/><path d="M20.5 16l-5-5-8.5 8"/>',
  max: '<rect x="6" y="6" width="12" height="12" rx="1"/>',
  clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
  undo: '<path d="M4 12a8 8 0 1 0 2.34-5.66L4 8.5"/><path d="M4 3.5v5h5"/>',
  archive: '<rect x="3.5" y="4.5" width="17" height="4" rx="1"/><path d="M5 8.5v10a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-10M10 12.5h4"/>',
  cloud: '<path d="M7 18.5a4.5 4.5 0 0 1-.6-8.96A6 6 0 0 1 18 10a4.25 4.25 0 0 1-.5 8.5z"/>',
  pull: '<path d="M12 5v14M6 13l6 6 6-6"/>',
  hex: '<path d="M19.48 9.21L22.11 10.72L22.11 13.76L19.48 15.27L16.85 13.76L16.85 10.72Z M15.74 15.69L18.37 17.20L18.37 20.24L15.74 21.75L13.12 20.24L13.12 17.20Z M8.26 15.69L10.88 17.20L10.88 20.24L8.26 21.75L5.63 20.24L5.63 17.20Z M4.52 9.21L7.15 10.72L7.15 13.76L4.52 15.27L1.89 13.76L1.89 10.72Z M8.26 2.73L10.88 4.24L10.88 7.28L8.26 8.79L5.63 7.28L5.63 4.24Z M15.74 2.73L18.37 4.24L18.37 7.28L15.74 8.79L13.12 7.28L13.12 4.24Z"/><path d="M12.00 9.21L14.62 10.72L14.62 13.76L12.00 15.27L9.38 13.76L9.38 10.72Z" fill="currentColor"/>',
};
export type IconName = keyof typeof P;
/** An icon as markup, with extra classes. */
export const ic = (n: IconName, cls = ""): string => `<svg class="ic${cls ? ` ${cls}` : ""}" viewBox="0 0 24 24" aria-hidden="true">${P[n]}</svg>`;

/** The one status mark: a small filled hexagon, never a dot or a pill. */
export type Status = "ready" | "starting" | "offline" | "idle";
const STATUS_WORD: Record<Status, string> = { ready: "Ready", starting: "Starting", offline: "Offline", idle: "Idle" };
export const hs = (st: Status, label = STATUS_WORD[st]): string =>
  `<svg class="hs ${st}" width="8" height="9" viewBox="0 0 10 11" shape-rendering="geometricPrecision" role="img" aria-label="${esc(label)}"><title>${esc(label)}</title><path d="M5 0.3l4.5 2.6v5.2L5 10.7 0.5 8.1V2.9z"/></svg>`;

/** The one loader: a grey hexagon outline with a light running around its edge, for work under way (a reply
 * thinking, a busy button, a loading panel). A wait for a result (measuring, the engine starting) is the pulsing
 * status mark instead. 13-14 px inline, 28 px centred in a panel. */
export const hexLoad = (size = 14, label = "Loading"): string => {
  const p = "M5 0.3l4.5 2.6v5.2L5 10.7 0.5 8.1V2.9z";
  return `<svg class="hl" width="${size}" height="${Math.round(size * 1.1)}" viewBox="-0.5 -0.5 11 12" role="img" aria-label="${esc(label)}"><path class="base" d="${p}"/><path class="glow" pathLength="100" d="${p}"/><path class="lit" pathLength="100" d="${p}"/></svg>`;
};

/** "+3 −1" in the add and remove colours; the minus count is left out when it is zero. */
export const counts = (a: number, d: number): string => `<span class="add">+${a}</span>${d ? ` <span class="del">\u2212${d}</span>` : ""}`;

export const errText = (e: unknown): string => {
  const m = e instanceof Error ? e.message : String(e);
  return m.replace(/^Error invoking remote method '[^']+': (Error: )?/, "");
};

/** A unified diff as the design draws it: one line per row, added and removed lines in their colours, the file
 * headers left out. */
export function diffRows(diff: string): string {
  return diff.split("\n").filter((l, i, all) => !l.startsWith("---") && !l.startsWith("+++") && !l.startsWith("\\") && !l.startsWith("diff --git") && !l.startsWith("index ") && !l.startsWith("new file mode") && (l || i < all.length - 1))
    .map((l) => `<div${l.startsWith("@@") ? ' class="h"' : l.startsWith("+") ? ' class="a"' : l.startsWith("-") ? ' class="d"' : ""}>${esc(l) || " "}</div>`).join("");
}

/** Added and removed lines of a unified diff. */
export function diffCounts(diff: string): [number, number] {
  let a = 0, d = 0;
  for (const l of diff.split("\n")) {
    if (l.startsWith("+") && !l.startsWith("+++")) a++;
    else if (l.startsWith("-") && !l.startsWith("---")) d++;
  }
  return [a, d];
}

/** Show an image full size over the window; a click closes it. */
export function lightbox(src: string): void {
  const lb = document.querySelector<HTMLElement>("#lb");
  if (!lb) return;
  (lb.querySelector("img") as HTMLImageElement).src = src;
  lb.classList.add("on");
}
