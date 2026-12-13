// The chat's project folder in the right panel: Files (the tree, with a viewer) and Changes (git, changes.ts). Everything
// is read on this computer by the agent, and only inside the opened folder; git runs as the user, with their identity
// and keys.
import type { ChatFolder } from "../../shared/api";
import { counts, errText, esc, ic, lightbox, size } from "../dom";
import { inlinePage, type Reader } from "../htmlpreview";
import { api } from "../store";
import { type Change, Changes } from "./changes";

interface Entry { path: string; dir: boolean }

/** The files the viewer shows as images, by extension. */
export const IMAGE = /\.(png|jpe?g|gif|webp|avif|bmp|ico|svg)$/i;
/** The pages the viewer renders as a preview. */
export const HTML = /\.html?$/i;
interface Viewing { path: string; text: string; error: string; image?: { url: string; size: number }; page?: string; big?: number; code?: boolean }

/** A changed file's counts as the tree and the Changes panel show them; "new" for a file git does not track yet. */
const changeCounts = (c: Change): string => (c.added == null ? `<span class="add">${c.code === "U" ? "new" : "changed"}</span>` : counts(c.added, c.removed ?? 0));

class Project {
  folder: ChatFolder | null = null;
  private entries = new Map<string, Entry[]>();
  private open = new Set<string>([""]);
  private viewing: Viewing | null = null;
  /** Keeps the picture fitted to the panel as it changes size. */
  private fit: ResizeObserver | null = null;
  private files: HTMLElement | null = null;
  /** The Changes pane, which reads the folder's git. */
  private git = new Changes({
    folder: () => this.folder,
    base: () => this.base(),
    req: (method, path, body, withMachine) => this.req(method, path, body, withMachine),
    refresh: () => this.refresh(),
  });
  /** Attach a file of the folder to the next question. */
  attach: (name: string, text: string) => void = () => {};
  /** The user picked a folder for the chat. */
  /** The changed-file count changed, so the title bar's Changes button can say it. */
  changed: () => void = () => {};

  /** Draw into these panes from now on. */
  bind(files: HTMLElement, changes: HTMLElement): void {
    this.files = files;
    files.addEventListener("click", (e) => this.clickFiles(e));
    this.git.bind(changes);
  }

  /** Files git lists as changed, staged or not, or null when that is not known (no folder, not a repository). */
  uncommitted(): Set<string> | null { return this.git.paths(); }

  count(): number { return this.git.count(); }

  private base(): string { return `/a/v1/folders/${encodeURIComponent((this.folder as ChatFolder).id)}`; }
  private req<T>(method: string, path: string, body?: unknown, withMachine = false): Promise<T> { return api.agent.request(method, path, body, withMachine) as Promise<T>; }

  /** Show `f` (or nothing for a chat without a folder) and read it again. */
  async show(f: ChatFolder | null): Promise<void> {
    if (f?.id !== this.folder?.id) {
      this.entries.clear(); this.open = new Set([""]); this.viewing = null;
      this.git.reset();
    }
    this.folder = f;
    await this.refresh();
  }

  async refresh(): Promise<void> {
    if (!this.folder) { this.draw(); this.changed(); return; }
    await Promise.all([...this.open].map((p) => this.loadDir(p)));
    await this.git.load();
    this.draw();
    this.changed();
  }

  private async loadDir(p: string): Promise<void> {
    const r = await this.req<{ entries: Entry[] }>("GET", `${this.base()}/tree?path=${encodeURIComponent(p)}&depth=1`).catch(() => ({ entries: [] as Entry[] }));
    this.entries.set(p, r.entries);
  }

  private treeRows(dir: string, depth: number): string {
    const g = this.git.git, changed = new Map([...(g?.staged || []), ...(g?.unstaged || [])].map((c) => [c.path, c]));
    return (this.entries.get(dir) || []).map((e) => {
      const name = e.path.split("/").pop() || e.path;
      const pad = `style="padding-left:${8 + depth * 16}px"`;
      if (e.dir) return `<button type="button" class="trow${this.open.has(e.path) ? " open" : ""}" data-dir="${esc(e.path)}" ${pad}>${ic("chev", "chev")}${ic("folder")}<span>${esc(name)}</span></button>` + (this.open.has(e.path) ? this.treeRows(e.path, depth + 1) : "");
      const c = changed.get(e.path);
      return `<button type="button" class="trow${c ? " mod" : ""}" data-file="${esc(e.path)}" ${pad}><i class="sp"></i>${ic("file")}<span>${esc(name)}</span>${c ? `<em>${changeCounts(c)}</em>` : ""}</button>`;
    }).join("");
  }

  private openFolder(): string {
    return `<p class="empty">Pick the chat's folder first</p>`;
  }

  draw(): void {
    if (!this.files) return;
    const f = this.folder, g = this.git.git;
    const ft = this.files.querySelector(".t") as HTMLElement, fb = this.files.querySelector(".pbody") as HTMLElement;
    this.fit?.disconnect(); this.fit = null;
    // a picture, a page or a message fills the panel and sits in its middle; code and the tree scroll
    fb.classList.toggle("vfill", !!f && !!this.viewing && (!!this.viewing.error || this.viewing.big != null || !this.viewing.code && !!(this.viewing.image || this.viewing.page)));
    // a text file's card runs the panel's full height, however short the file; a long one scrolls inside it
    fb.classList.toggle("codefill", !!f && !!this.viewing && !this.viewing.error && this.viewing.big == null && (!!this.viewing.code || !(this.viewing.image || this.viewing.page)));
    const fadd = this.files.querySelector("[data-fadd]") as HTMLElement;
    fadd.hidden = !this.viewing || !!this.viewing.error || ((!!this.viewing.image || !!this.viewing.page) && !this.viewing.code) || this.viewing.big != null;
    if (!f) { ft.innerHTML = `${ic("folder")}<b>Files</b>`; fb.innerHTML = this.openFolder(); }
    else if (this.viewing) {
      const v = this.viewing, svg = /\.svg$/i.test(v.path) && !!v.image;
      // an SVG flips between its picture and its source, a page between its preview and its source
      const flip = svg ? `<button type="button" class="icon" data-fsvg aria-label="${v.code ? "Image" : "Code"}" title="${v.code ? "Show the image" : "Show the code"}">${ic(v.code ? "image" : "code")}</button>`
        : v.page ? `<button type="button" class="icon" data-fsvg aria-label="${v.code ? "Preview" : "Code"}" title="${v.code ? "Show the preview" : "Show the code"}">${ic(v.code ? "eye" : "code")}</button>` : "";
      const reload = v.page && !v.code ? `<button type="button" class="icon" data-freload aria-label="Reload" title="Reload">${ic("redo")}</button>` : "";
      // copy and save, for what the viewer has: a picture saves as the file; its source (and any text) copies as text
      const canCopy = !v.error && v.big == null && (!v.image || svg);
      const canSave = !v.error && v.big == null;
      const copy = canCopy ? `<button type="button" class="icon" data-fcopy aria-label="Copy contents" title="Copy contents">${ic("copy")}</button>` : "";
      const save = canSave ? `<button type="button" class="icon" data-fsave aria-label="Save a copy" title="Save a copy">${ic("dl")}</button>` : "";
      const parts = v.path.split("/"), file = parts.pop() as string;
      ft.innerHTML = `<button type="button" class="icon" data-fback aria-label="Back to files" title="Back to files">${ic("back")}</button>`
        + `<p class="fpath" title="${esc([f.name, ...parts, file].join(" / "))}"><span class="fdir">${esc([f.name, ...parts].join(" / "))}</span><span class="fsep"> / </span><b>${esc(file)}</b></p><span class="fgrp">${flip}${reload}${copy}${save}</span>`;
      if (v.error) fb.innerHTML = `<p class="empty">${esc(v.error)}</p>`;
      else if (v.big != null) fb.innerHTML = `<p class="empty">Too large to preview, ${esc(size(v.big))}</p>`;
      // an image goes in as an <img> from a data URL, never inlined into the page, so an SVG's scripts cannot run
      else if (v.image && !v.code) {
        fb.innerHTML = `<div class="imgv"><button type="button" class="imgbox" data-fzoom title="Open full size"><img alt="${esc(v.path)}" src="${esc(v.image.url)}"></button><p class="imeta">${esc(size(v.image.size))}</p></div>`;
        const img = fb.querySelector("img") as HTMLImageElement, meta = fb.querySelector(".imeta") as HTMLElement, area = fb.querySelector(".imgv") as HTMLElement;
        // contain in the room the panel leaves (less the size line), never past twice its own size
        const place = () => {
          if (!img.naturalWidth) return;
          const r = area.getBoundingClientRect(), w = r.width - 24, h = r.height - 24 - meta.offsetHeight - 8;
          const k = Math.max(0.05, Math.min(2, w / img.naturalWidth, h / img.naturalHeight));
          img.style.width = `${Math.round(img.naturalWidth * k)}px`; img.style.height = `${Math.round(img.naturalHeight * k)}px`;
        };
        this.fit = new ResizeObserver(place); this.fit.observe(area);
        const say = () => { if (img.naturalWidth) meta.textContent = `${img.naturalWidth} × ${img.naturalHeight} px · ${size(v.image!.size)}`; place(); };
        if (img.complete) say(); else img.addEventListener("load", say, { once: true });
      } else if (v.page && !v.code) {
        // the page runs sandboxed to scripts alone, served with a CSP that blocks the network (see main/preview.ts)
        fb.innerHTML = `<iframe class="htmlv" sandbox="allow-scripts" referrerpolicy="no-referrer" title="${esc(v.path)}" src="${esc(v.page)}"></iframe>`;
      } else fb.innerHTML = `<div class="code wrap">${v.text.replace(/\n$/, "").split("\n").map((l, i) => `<div><i>${i + 1}</i><span>${esc(l)}</span></div>`).join("")}</div>`;
    } else {
      ft.innerHTML = `${ic("folder")}<b title="${esc(f.path)}">${esc(f.name)}</b>${g ? `${ic("branch")}<span>${esc(g.branch)}</span>` : ""}`;
      fb.innerHTML = `<div class="tree">${this.treeRows("", 0) || '<p class="empty">This folder is empty</p>'}</div>`;
    }
    this.git.draw();
  }

  private clickFiles(e: Event): void {
    const t = e.target as HTMLElement;
    if (t.closest("[data-fback]")) { this.viewing = null; this.draw(); return; }
    if (t.closest("[data-fzoom]") && this.viewing?.image) { lightbox(this.viewing.image.url); return; }
    if (t.closest("[data-fcopy]") && this.viewing) { void this.copyFile(); return; }
    if (t.closest("[data-fsave]") && this.viewing) { void this.saveFile(); return; }
    if (t.closest("[data-fsvg]") && this.viewing) { void this.flipSvg(); return; }
    if (t.closest("[data-freload]") && this.viewing?.page) { void this.openFile(this.viewing.path); return; }
    if (t.closest("[data-fadd]") && this.viewing) { this.attach(this.viewing.path.split("/").pop() || this.viewing.path, this.viewing.text); return; }
    const d = t.closest<HTMLElement>("[data-dir]");
    if (d) {
      const p = d.dataset.dir as string;
      if (this.open.has(p)) { this.open.delete(p); this.draw(); } else { this.open.add(p); void this.loadDir(p).then(() => this.draw()); }
      return;
    }
    const f = t.closest<HTMLElement>("[data-file]");
    if (f) void this.openFile(f.dataset.file as string);
  }

  /** A file of the folder in the viewer: an image as a picture (up to the agent's preview cap), anything else as text. */
  async openFile(p: string): Promise<void> {
    if (!this.folder) return;
    try {
      if (IMAGE.test(p)) {
        const r = await this.req<{ size: number; mime: string; base64?: string; too_large?: boolean }>("GET", `${this.base()}/file?path=${encodeURIComponent(p)}&bytes=true`);
        this.viewing = r.too_large || !r.base64 ? { path: p, text: "", error: "", big: r.size } : { path: p, text: "", error: "", image: { url: `data:${r.mime};base64,${r.base64}`, size: r.size } };
      } else {
        const r = await this.req<{ text: string }>("GET", `${this.base()}/file?path=${encodeURIComponent(p)}`);
        this.viewing = { path: p, text: r.text, error: "" };
        if (HTML.test(p)) this.viewing.page = await api.preview.put(await inlinePage(r.text, p, this.reader()));
      }
    } catch (x) { this.viewing = { path: p, text: "", error: errText(x) }; }
    this.draw();
  }

  /** The folder's files for a page's preview: text, and images as data URLs. */
  private reader(): Reader {
    const q = (p: string) => `${this.base()}/file?path=${encodeURIComponent(p)}`;
    return {
      text: async (p) => (await this.req<{ text: string }>("GET", q(p))).text,
      dataUrl: async (p) => {
        const r = await this.req<{ mime: string; base64?: string }>("GET", `${q(p)}&bytes=true`);
        return r.base64 ? `data:${r.mime};base64,${r.base64}` : "";
      },
    };
  }

  /** The file's text, read when the viewer shows a picture instead. */
  private async textOf(v: Viewing): Promise<string> {
    if (!v.text && v.image) v.text = (await this.req<{ text: string }>("GET", `${this.base()}/file?path=${encodeURIComponent(v.path)}`)).text;
    return v.text;
  }

  private async copyFile(): Promise<void> {
    const v = this.viewing;
    if (!v) return;
    try { await navigator.clipboard.writeText(await this.textOf(v)); } catch (x) { v.error = errText(x); this.draw(); }
  }

  /** Hands the file to the system's download, named as it is in the folder. */
  private async saveFile(): Promise<void> {
    const v = this.viewing;
    if (!v) return;
    try {
      const href = v.image && !/\.svg$/i.test(v.path) ? v.image.url : URL.createObjectURL(new Blob([await this.textOf(v)], { type: "text/plain" }));
      const a = document.createElement("a");
      a.href = href; a.download = v.path.split("/").pop() as string;
      a.click();
      if (href.startsWith("blob:")) setTimeout(() => URL.revokeObjectURL(href), 10000);
    } catch (x) { v.error = errText(x); this.draw(); }
  }

  /** An SVG's picture or its source, read as text the first time. */
  private async flipSvg(): Promise<void> {
    const v = this.viewing;
    if (!v) return;
    if (!v.code && !v.text) {
      try { v.text = (await this.req<{ text: string }>("GET", `${this.base()}/file?path=${encodeURIComponent(v.path)}`)).text; } catch (x) { v.error = errText(x); }
    }
    v.code = !v.code;
    this.draw();
  }
}

/** The one project panel; the chat tells it which folder to show. */
export const project = new Project();
