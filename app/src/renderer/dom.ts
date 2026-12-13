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

const svg = (body: string, vb = "0 0 16 16"): string => `<svg class="ic" viewBox="${vb}" aria-hidden="true">${body}</svg>`;
export const ICON = {
  copy: svg('<path d="M10.5 5.5V4.5a2 2 0 0 0-2-2h-4a2 2 0 0 0-2 2v4a2 2 0 0 0 2 2h1"/><rect x="5.5" y="5.5" width="8" height="8" rx="2"/>'),
  search: svg('<circle cx="7" cy="7" r="4.5"/><path d="M10.5 10.5 14 14"/>'),
  plus: svg('<path d="M8 3v10M3 8h10"/>'),
  close: svg('<path d="M4 4l8 8M12 4l-8 8"/>'),
  server: svg('<rect x="2.5" y="3" width="11" height="4" rx="1"/><rect x="2.5" y="9" width="11" height="4" rx="1"/><path d="M5 5h.01M5 11h.01"/>'),
  laptop: svg('<rect x="3" y="3.5" width="10" height="7" rx="1"/><path d="M1.5 12.5h13"/>'),
  pulse: svg('<path d="M1.5 8h3l1.5-4 3 8 1.5-4h4"/>'),
  doc: svg('<path d="M4 1.5h5l3 3v10H4z"/><path d="M9 1.5v3h3"/>'),
  up: svg('<path d="M4 10l4-4 4 4"/>'),
  down: svg('<path d="M4 6l4 4 4-4"/>'),
  edit: svg('<path d="M10.5 2.5l3 3L6 13H3v-3z"/>'),
  run: svg('<path d="M3 4l4 4-4 4M8.5 12.5h4.5"/>'),
  folder: svg('<path d="M1.5 4a1 1 0 0 1 1-1h3.5l1.5 1.5h6a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"/>'),
  branch: svg('<circle cx="4.5" cy="3.5" r="1.5"/><circle cx="4.5" cy="12.5" r="1.5"/><circle cx="11.5" cy="5.5" r="1.5"/><path d="M4.5 5v6M11.5 7c0 2.5-2 3-7 4"/>'),
};

export const MARK = `<svg viewBox="0 0 64 64" aria-hidden="true"><defs><linearGradient id="ember" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#FFC566"/><stop offset="0.55" stop-color="#F2662B"/><stop offset="1" stop-color="#C9461C"/></linearGradient></defs><polygon points="47.59,23.90 54.60,27.95 54.60,36.05 47.59,40.10 40.57,36.05 40.57,27.95" fill="#2C353E"/><polygon points="39.79,37.40 46.81,41.45 46.81,49.55 39.79,53.60 32.78,49.55 32.78,41.45" fill="#222A31"/><polygon points="24.21,37.40 31.22,41.45 31.22,49.55 24.21,53.60 17.19,49.55 17.19,41.45" fill="#2C353E"/><polygon points="16.41,23.90 23.43,27.95 23.43,36.05 16.41,40.10 9.40,36.05 9.40,27.95" fill="#222A31"/><polygon points="24.21,10.40 31.22,14.45 31.22,22.55 24.21,26.60 17.19,22.55 17.19,14.45" fill="#3A4550"/><polygon points="39.79,10.40 46.81,14.45 46.81,22.55 39.79,26.60 32.78,22.55 32.78,14.45" fill="#2C353E"/><polygon points="32.00,23.90 39.01,27.95 39.01,36.05 32.00,40.10 24.99,36.05 24.99,27.95" fill="url(#ember)"/></svg>`;

export const errText = (e: unknown): string => {
  const m = e instanceof Error ? e.message : String(e);
  return m.replace(/^Error invoking remote method '[^']+': (Error: )?/, "");
};

/** A unified diff as lines with their kind, for the code frame. */
export function diffLines(diff: string): string {
  return diff.split("\n").filter((l) => l && !l.startsWith("---") && !l.startsWith("+++") && !l.startsWith("\\")).map((l) => {
    const cls = l.startsWith("@@") ? "hunk" : l.startsWith("+") ? "add" : l.startsWith("-") ? "del" : "";
    return cls ? `<span class="${cls}">${esc(l)}</span>` : `${esc(l)}\n`;
  }).join("");
}
