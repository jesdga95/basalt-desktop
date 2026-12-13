// The file picker: one panel for the paired server's files (through its Manager, /m/v1/fs) and for this computer's
// (through the agent, /a/v1/fs, the same answers), picking a file with accepted extensions or a folder. A bar with up
// one folder, the path as buttons and a filter; shortcuts and the disks on the left; the folder's entries, folders
// first; the pick and the buttons at the foot. Only the folder on screen is read, and only while the panel is open.
import { panelDialog } from "./dialog";
import { errText, esc, ic, midCut, size } from "./dom";
import { api, req } from "./store";

export type Side = "server" | "local";

export interface PickOptions {
  mode: "file" | "folder";
  side: Side;
  title: string;
  /** The primary button. */
  yes: string;
  /** The folder it opens at; else the models folder, else home. */
  start?: string;
  /** File mode: the extensions that may be picked, such as ".basalt"; without it any file may be. */
  accept?: string[];
  /** File mode: more than one file may be picked (Cmd/Ctrl-click toggles, Shift-click takes a range). */
  multi?: boolean;
}

export interface Picked { path: string; name: string; model?: string; size?: number; free?: number | null }

export interface FsEntry { name: string; kind: "dir" | "file"; size?: number; model?: string }
export interface Listing { path: string; parent: string | null; crumbs: { name: string; path: string }[]; writable: boolean; free_bytes: number | null; entries: FsEntry[] }
export interface Disk { label: string; mount: string; free_bytes: number; total_bytes: number }
export interface Places { home: string | null; downloads: string | null; models: string | null; disks: Disk[]; name?: string }

const fsGet = <T>(side: Side, route: string): Promise<T> =>
  side === "server" ? req<T>("GET", `/m/v1/fs/${route}`) : (api.agent.request("GET", `/a/v1/fs/${route}`) as Promise<T>);

/** A file's size the way a file manager shows it: 2 KB, 212 MB, 21.4 GB. */
export const fileSize = (b: number): string => (b < 1e6 ? `${b ? Math.max(1, Math.round(b / 1e3)) : 0} KB` : size(b));

/** A folder joined with a name, with the folder's own separator. */
export function join(dir: string, name: string): string {
  const sep = /^[A-Za-z]:\\/.test(dir) || dir.startsWith("\\\\") ? "\\" : "/";
  return dir.endsWith(sep) ? dir + name : dir + sep + name;
}

/** The folder above, from the path alone (for a folder that could not be read). */
export function parentOf(dir: string): string | null {
  const m = dir.replace(/[\\/]+$/, "").match(/^(.*[\\/])[^\\/]+$/);
  if (!m) return null;
  const up = m[1];
  return up === "/" || /^[A-Za-z]:\\$/.test(up) ? up : up.replace(/[\\/]$/, "");
}

/** The crumbs of a path from the path alone, for a folder that could not be read. */
export function crumbsOf(dir: string): { name: string; path: string }[] {
  const out: { name: string; path: string }[] = [];
  for (let p: string | null = dir; p; p = parentOf(p)) out.unshift({ name: p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? "", path: p });
  return out;
}

/** The entries the filter lets through: by file name or the pack's model name. */
export const visible = (entries: FsEntry[], q: string): FsEntry[] => {
  const s = q.trim().toLowerCase();
  return s ? entries.filter((e) => e.name.toLowerCase().includes(s) || (e.model ?? "").toLowerCase().includes(s)) : entries;
};

export const accepts = (e: FsEntry, o: Pick<PickOptions, "mode" | "accept">): boolean =>
  e.kind === "dir" || (o.mode === "file" && (!o.accept || o.accept.some((x) => e.name.toLowerCase().endsWith(x.toLowerCase()))));

/** One row: a folder opens, an accepted file can be picked, anything else is shown dimmed. */
export function rowHtml(e: FsEntry, i: number, o: Pick<PickOptions, "mode" | "accept">, selected: boolean): string {
  const dir = e.kind === "dir", ok = accepts(e, o), pack = !dir && e.name.toLowerCase().endsWith(".basalt");
  const name = e.model ? `${esc(e.model)}<em>${esc(e.name)}</em>` : esc(e.name);
  return `<button type="button" class="fr${ok ? "" : " dim"}" role="option" aria-selected="${selected}" data-i="${i}"${dir ? " data-dir" : ""}${ok ? "" : " disabled"}>`
    + `${ic(dir ? "folder" : pack ? "cube" : "file")}<span class="n">${name}</span><span class="m">${dir || e.size == null ? "" : fileSize(e.size)}</span></button>`;
}

/** What the list says when it has no rows. */
export function emptyLine(o: Pick<PickOptions, "mode" | "accept">, q: string): string {
  return q.trim() ? "Nothing here matches." : o.mode === "file" && o.accept ? "No model files in this folder." : "This folder is empty.";
}

/** A refused folder in a plain sentence. */
export function refusedLine(message: string): string {
  if (/permission denied/i.test(message)) return "You don't have permission to open this folder.";
  if (/does not exist/i.test(message)) return "This folder does not exist.";
  return message;
}

/** The path as buttons, the root named after the machine; with `tail`, only the root and the last `tail` folders. */
export function crumbsHtml(crumbs: { name: string; path: string }[], root: string, tail = Infinity): string {
  const btn = (c: { name: string; path: string }, i: number) => `<button type="button" data-go="${esc(c.path)}" title="${esc(c.path)}">${esc(i === 0 && (c.name === "" || c.path === "/") ? root : c.name)}</button>`;
  const all = crumbs.map(btn);
  const shown = all.length > tail + 1 ? [all[0], `<span class="more">...</span>`, ...all.slice(-tail)] : all;
  return shown.join("<i>/</i>");
}

/** Open the picker; the pick, or null when it is closed. */
export async function pick(o: PickOptions): Promise<Picked | null> {
  return (await pickMany({ ...o, multi: false }))?.[0] ?? null;
}

/** Open the picker for one or more files; the picks, or null when it is closed. */
export function pickMany(o: PickOptions): Promise<Picked[] | null> {
  const local = o.side === "local";
  const mac = api.window.platform === "darwin";
  return panelDialog<Picked[]>({
    label: o.title,
    cls: "fp",
    key: "picker",
    build(card, done) {
      card.innerHTML = `<div class="fp-h"><h3>${esc(o.title)}</h3><span class="where">${local ? (mac ? "On this Mac" : "On this PC") : "On server"}</span><button type="button" class="icon x" data-x aria-label="Close">${ic("x")}</button></div>`
        + `<div class="fp-bar"><button type="button" class="icon" data-up aria-label="Up one folder" title="Up one folder">${ic("up")}</button><div class="crumbs"></div><label class="fp-find">${ic("search")}<input placeholder="Filter" aria-label="Filter this folder" spellcheck="false"></label></div>`
        + `<div class="fp-body"><nav class="fp-side"></nav><div class="fp-list" role="listbox"></div></div>`
        + `<div class="fp-f"><div class="sel"></div><button type="button" class="btn" data-cancel>Cancel</button><button type="button" class="btn primary" data-ok disabled>${esc(o.yes)}</button></div>`;
      const $ = <T extends HTMLElement = HTMLElement>(s: string) => card.querySelector(s) as T;
      const input = $<HTMLInputElement>(".fp-find input");
      let places: Places | null = null, listing: Listing | null = null, dir = "", error = "", loading = false, q = "", chosen = new Set<string>(), anchor = -1, seq = 0, closed = false;
      const shown = () => visible(listing?.entries ?? [], q);
      /** The files chosen in this folder, in the folder's order. */
      const picked = () => (listing?.entries ?? []).filter((e) => e.kind === "file" && chosen.has(e.name) && accepts(e, o));
      const root = () => (local ? places?.name || "this computer" : "server");

      function drawSide(): void {
        if (!places) return;
        const short = [[places.home, "home", "Home"], [places.models, "cube", "Models folder"], [places.downloads, "dl", "Downloads"]] as const;
        $(".fp-side").innerHTML = short.filter(([p]) => p).map(([p, i, n]) => `<button type="button" data-go="${esc(p)}">${ic(i)}${n}</button>`).join("")
          + (places.disks.length ? `<div class="lbl">Disks</div>${places.disks.map((d) => `<button type="button" data-go="${esc(d.mount)}">${ic("disk")}<span>${esc(d.label)}</span><small>${size(d.free_bytes)} free</small></button>`).join("")}` : "");
      }

      function draw(): void {
        const path = listing?.path ?? dir;
        // the whole path when it fits; else the root and as many of the last folders as fit
        const bar = $(".crumbs"), crumbs = listing?.crumbs ?? crumbsOf(dir);
        bar.innerHTML = crumbsHtml(crumbs, root());
        for (let tail = crumbs.length - 2; tail >= 1 && bar.scrollWidth > bar.clientWidth; tail--) bar.innerHTML = crumbsHtml(crumbs, root(), tail);
        card.querySelectorAll<HTMLElement>(".fp-side [data-go]").forEach((b) => b.toggleAttribute("aria-current", b.dataset.go === path));
        ($("[data-up]") as HTMLButtonElement).disabled = !(listing ? listing.parent : parentOf(dir));
        const list = $(".fp-list");
        if (error) list.innerHTML = `<p class="fp-note">${esc(refusedLine(error))}</p>`;
        else if (!listing) list.innerHTML = loading ? `<p class="fp-note">Opening this folder</p>` : "";
        else {
          const rows = shown().map((e, i) => rowHtml(e, i, o, chosen.has(e.name))).join("");
          list.innerHTML = rows || `<div class="fp-empty">${emptyLine(o, q)}</div>`;
        }
        drawFoot();
      }

      /** The pick at the foot, and whether the primary may be pressed. */
      function drawFoot(): void {
        const s = $(".fp-f .sel"), yes = $<HTMLButtonElement>("[data-ok]");
        if (o.mode === "folder") {
          const ok = !!listing && !error && listing.writable;
          s.innerHTML = listing && !error ? `<span class="p" title="${esc(listing.path)}">${esc(midCut(listing.path, 64))}</span><span>${listing.writable ? (listing.free_bytes != null ? `${size(listing.free_bytes)} free` : "") : "Read only"}</span>` : `<span class="hint">Pick a folder</span>`;
          yes.disabled = !ok;
        } else {
          const es = picked();
          const one = es.length === 1 && listing ? join(listing.path, es[0].name) : "";
          s.innerHTML = one ? `<span class="p" title="${esc(one)}">${esc(midCut(one, 72))}</span>`
            : es.length ? `<span class="p">${es.length} files</span><span>${fileSize(es.reduce((n, e) => n + (e.size ?? 0), 0))}</span>`
            : `<span class="hint">${o.accept ? `Pick a ${esc(o.accept.join(" or "))} file` : o.multi ? "Pick files" : "Pick a file"}</span>`;
          yes.disabled = !es.length;
          if (o.multi) yes.textContent = es.length ? `${o.yes} ${es.length} ${es.length === 1 ? "file" : "files"}` : o.yes;
        }
      }

      async function go(path: string): Promise<void> {
        const mine = ++seq;
        dir = path; chosen.clear(); anchor = -1; error = ""; loading = false;
        // the old folder stays on screen for a quick answer; a slow one says it is opening
        const slow = window.setTimeout(() => { if (mine === seq) { loading = true; listing = null; draw(); } }, 200);
        try {
          const l = await fsGet<Listing>(o.side, `list?path=${encodeURIComponent(path)}`);
          if (mine !== seq || closed) return;
          listing = l; dir = l.path;
        } catch (e) {
          if (mine !== seq || closed) return;
          listing = null; error = errText(e);
        } finally { window.clearTimeout(slow); }
        loading = false;
        draw();
      }

      async function submit(): Promise<void> {
        if (o.mode === "file") {
          const es = picked();
          if (listing && es.length) finish(es.map((e) => ({ path: join(listing!.path, e.name), name: e.name, model: e.model, size: e.size })));
          return;
        }
        if (!listing) return;
        // the folder is read again: it still exists and can be written to
        const path = listing.path;
        try {
          const l = await fsGet<Listing>(o.side, `list?path=${encodeURIComponent(path)}`);
          if (!l.writable) { listing = l; draw(); return; }
          finish([{ path: l.path, name: l.crumbs[l.crumbs.length - 1]?.name ?? l.path, free: l.free_bytes }]);
        } catch (e) { listing = null; error = errText(e); draw(); }
      }
      function finish(v: Picked[] | null): void { closed = true; seq++; done(v); }

      card.addEventListener("click", (ev) => {
        const t = ev.target as HTMLElement;
        if (t.closest("[data-x], [data-cancel]")) { finish(null); return; }
        if (t.closest("[data-ok]")) { void submit(); return; }
        if (t.closest("[data-up]")) { const up = listing ? listing.parent : parentOf(dir); if (up) void go(up); return; }
        const g = t.closest<HTMLElement>("[data-go]");
        if (g) { void go(g.dataset.go as string); return; }
        const r = t.closest<HTMLButtonElement>(".fr");
        if (r && !r.disabled && listing) {
          const e = shown()[Number(r.dataset.i)];
          if (!e) return;
          if (e.kind === "dir") void go(join(listing.path, e.name));
          else {
            // the rows stay as they are, so a double click lands on the same one
            const i = Number(r.dataset.i), rows = shown(), m = ev as MouseEvent;
            if (o.multi && m.shiftKey && anchor >= 0) {
              chosen = new Set(rows.slice(Math.min(anchor, i), Math.max(anchor, i) + 1).filter((x) => x.kind === "file" && accepts(x, o)).map((x) => x.name));
            } else if (o.multi && (m.metaKey || m.ctrlKey)) {
              if (!chosen.delete(e.name)) chosen.add(e.name);
              anchor = i;
            } else { chosen = new Set([e.name]); anchor = i; }
            card.querySelectorAll(".fr").forEach((x) => x.setAttribute("aria-selected", String(chosen.has(rows[Number((x as HTMLElement).dataset.i)]?.name))));
            drawFoot();
          }
        }
      });
      card.addEventListener("dblclick", (ev) => {
        const r = (ev.target as HTMLElement).closest<HTMLButtonElement>(".fr");
        if (r && !r.disabled && !r.hasAttribute("data-dir") && o.mode === "file") { const e = shown()[Number(r.dataset.i)]; if (e) { chosen = new Set([e.name]); void submit(); } }
      });
      input.addEventListener("input", () => { q = input.value; anchor = -1; draw(); });

      draw();
      input.focus();
      void fsGet<Places>(o.side, "places").then((p) => {
        if (closed) return;
        places = p; drawSide();
        if (!dir) void go(o.start || p.models || p.home || "/"); else draw();
      }, (e) => { if (!closed) { error = errText(e); draw(); } });
      if (o.start) void go(o.start);
    },
  });
}

/** An alias for a model name: lowercase words joined by dashes, unique among `taken`. */
export function slugAlias(name: string, taken: string[]): string {
  const base = name.toLowerCase().replace(/[^a-z0-9.]+/g, "-").replace(/^-+|-+$/g, "") || "model";
  let a = base;
  for (let n = 2; taken.includes(a); n++) a = `${base}-${n}`;
  return a;
}
