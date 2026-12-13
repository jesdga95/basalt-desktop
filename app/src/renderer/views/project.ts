// The chat's project folder in the right panel: Files (the tree, with a viewer) and Changes (git: the diff per file, a
// commit message the model drafts, Commit and Push). Everything is read on this computer by the agent, and only inside
// the opened folder; git runs as the user, with their identity and keys.
import type { ChatFolder } from "../../shared/api";
import { counts, diffRows, errText, esc, ic, lightbox, size } from "../dom";
import { inlinePage, type Reader } from "../htmlpreview";
import { api, loadedModel } from "../store";

interface Entry { path: string; dir: boolean }
interface Change { path: string; code: string; added: number | null; removed: number | null }
interface Git { branch: string; upstream: string | null; ahead: number; behind: number; remote: boolean; changes: Change[] }

const NOT_REPO = /not a git repository/i;
/** The files the viewer shows as images, by extension. */
export const IMAGE = /\.(png|jpe?g|gif|webp|avif|bmp|ico|svg)$/i;
/** The pages the viewer renders as a preview. */
export const HTML = /\.html?$/i;
interface Viewing { path: string; text: string; error: string; image?: { url: string; size: number }; page?: string; big?: number; code?: boolean }

/** A changed file's counts as the tree and the Changes panel show them; "new" for a file git does not track yet. */
const changeCounts = (c: Change): string => (c.added == null ? `<span class="add">${c.code === "??" ? "new" : "changed"}</span>` : counts(c.added, c.removed ?? 0));

class Project {
  folder: ChatFolder | null = null;
  private entries = new Map<string, Entry[]>();
  private open = new Set<string>([""]);
  private git: Git | null = null;
  private gitErr = "";
  private viewing: Viewing | null = null;
  /** Keeps the picture fitted to the panel as it changes size. */
  private fit: ResizeObserver | null = null;
  private diffs = new Map<string, string>();
  private unfolded = new Set<string>();
  private message = "";
  private drafted = "";
  private drafting = false;
  private committed: { hash: string; message: string } | null = null;
  private busy: "" | "commit" | "push" = "";
  private note = "";
  private files: HTMLElement | null = null;
  private changes: HTMLElement | null = null;
  /** Attach a file of the folder to the next question. */
  attach: (name: string, text: string) => void = () => {};
  /** The user picked a folder for the chat. */
  /** The changed-file count changed, so the title bar's Changes button can say it. */
  changed: () => void = () => {};

  /** Draw into these panes from now on. */
  bind(files: HTMLElement, changes: HTMLElement): void {
    this.files = files; this.changes = changes;
    files.addEventListener("click", (e) => this.clickFiles(e));
    changes.addEventListener("click", (e) => this.clickChanges(e));
    changes.addEventListener("input", (e) => { const t = e.target as HTMLTextAreaElement; if (t.dataset.msg !== undefined) { this.message = t.value; this.commitState(); } });
  }

  /** Files git lists as changed, or null when that is not known (no folder, not a repository). */
  uncommitted(): Set<string> | null {
    return this.git ? new Set(this.git.changes.map((c) => c.path)) : null;
  }

  count(): number { return this.git?.changes.length ?? 0; }

  private base(): string { return `/a/v1/folders/${encodeURIComponent((this.folder as ChatFolder).id)}`; }
  private req<T>(method: string, path: string, body?: unknown, withMachine = false): Promise<T> { return api.agent.request(method, path, body, withMachine) as Promise<T>; }

  /** Show `f` (or nothing for a chat without a folder) and read it again. */
  async show(f: ChatFolder | null): Promise<void> {
    if (f?.id !== this.folder?.id) {
      this.entries.clear(); this.open = new Set([""]); this.viewing = null; this.git = null; this.gitErr = ""; this.note = "";
      this.diffs.clear(); this.unfolded.clear(); this.message = ""; this.drafted = ""; this.committed = null;
    }
    this.folder = f;
    await this.refresh();
  }

  async refresh(): Promise<void> {
    if (!this.folder) { this.draw(); this.changed(); return; }
    await Promise.all([...this.open].map((p) => this.loadDir(p)));
    const before = this.git?.changes.map((c) => `${c.path}${c.added}${c.removed}`).join() ?? "";
    try { this.git = await this.req<Git>("GET", `${this.base()}/git`); this.gitErr = ""; } catch (e) { this.git = null; this.gitErr = errText(e); }
    const g = this.git;
    if (g && g.changes.map((c) => `${c.path}${c.added}${c.removed}`).join() !== before) {
      // the diffs and the drafted message were for other changes
      this.diffs.clear();
      if (this.message === this.drafted) this.message = "";
      this.drafted = "";
      if (g.changes.length) this.committed = null;
    }
    if (g && !this.unfolded.size && g.changes[0]) this.unfolded.add(g.changes[0].path);
    await Promise.all([...this.unfolded].filter((p) => g?.changes.some((c) => c.path === p) && !this.diffs.has(p)).map((p) => this.loadDiff(p)));
    this.draw();
    this.changed();
    if (this.changes?.closest(".pane.on")) void this.draft();
  }

  /** The panel opened Changes: write a commit message for the changes, once. */
  async draft(): Promise<void> {
    const model = loadedModel();
    if (!this.folder || !this.git?.changes.length || this.message || this.drafting || !model) return;
    this.drafting = true; this.draw();
    try {
      const r = await this.req<{ message: string }>("POST", `${this.base()}/git/message`, { model }, true);
      if (!this.message) { this.message = r.message; this.drafted = r.message; }
    } catch (e) { this.note = errText(e); }
    this.drafting = false; this.draw();
  }

  private async loadDir(p: string): Promise<void> {
    const r = await this.req<{ entries: Entry[] }>("GET", `${this.base()}/tree?path=${encodeURIComponent(p)}&depth=1`).catch(() => ({ entries: [] as Entry[] }));
    this.entries.set(p, r.entries);
  }

  private async loadDiff(p: string): Promise<void> {
    const r = await this.req<{ diff: string }>("GET", `${this.base()}/git/diff?path=${encodeURIComponent(p)}`).catch((e) => ({ diff: `@@ ${errText(e)}` }));
    this.diffs.set(p, r.diff);
  }

  private treeRows(dir: string, depth: number): string {
    const changed = new Map((this.git?.changes || []).map((c) => [c.path, c]));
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
    if (!this.files || !this.changes) return;
    const f = this.folder, g = this.git;
    const ft = this.files.querySelector(".t") as HTMLElement, fb = this.files.querySelector(".pbody") as HTMLElement;
    this.fit?.disconnect(); this.fit = null;
    // a picture, a page or a message fills the panel and sits in its middle; code and the tree scroll
    fb.classList.toggle("vfill", !!f && !!this.viewing && (!!this.viewing.error || this.viewing.big != null || !this.viewing.code && !!(this.viewing.image || this.viewing.page)));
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
      ft.innerHTML = `<button type="button" class="icon" data-fback aria-label="Back to files" title="Back to files">${ic("back")}</button><span class="fgrp">${flip}${reload}${copy}${save}</span>`;
      const parts = v.path.split("/"), file = parts.pop() as string;
      const pathLine = `<p class="fpath"><span class="fdir">${esc([f.name, ...parts].join(" / "))}</span><span class="fsep"> / </span><b>${esc(file)}</b></p>`;
      if (v.error) fb.innerHTML = pathLine + `<p class="empty">${esc(v.error)}</p>`;
      else if (v.big != null) fb.innerHTML = pathLine + `<p class="empty">Too large to preview, ${esc(size(v.big))}</p>`;
      // an image goes in as an <img> from a data URL, never inlined into the page, so an SVG's scripts cannot run
      else if (v.image && !v.code) {
        fb.innerHTML = pathLine + `<div class="imgv"><button type="button" class="imgbox" data-fzoom title="Open full size"><img alt="${esc(v.path)}" src="${esc(v.image.url)}"></button><p class="imeta">${esc(size(v.image.size))}</p></div>`;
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
        fb.innerHTML = pathLine + `<iframe class="htmlv" sandbox="allow-scripts" referrerpolicy="no-referrer" title="${esc(v.path)}" src="${esc(v.page)}"></iframe>`;
      } else fb.innerHTML = pathLine + `<div class="code wrap">${v.text.replace(/\n$/, "").split("\n").map((l, i) => `<div><i>${i + 1}</i><span>${esc(l)}</span></div>`).join("")}</div>`;
    } else {
      ft.innerHTML = `${ic("folder")}<b title="${esc(f.path)}">${esc(f.name)}</b>${g ? `${ic("branch")}<span>${esc(g.branch)}</span>` : ""}`;
      fb.innerHTML = `<div class="tree">${this.treeRows("", 0) || '<p class="empty">This folder is empty</p>'}</div>`;
    }
    const ct = this.changes.querySelector(".t") as HTMLElement, cb = this.changes.querySelector(".pbody") as HTMLElement, foot = this.changes.querySelector(".pfoot") as HTMLElement;
    foot.hidden = true;
    if (!f) { ct.innerHTML = `${ic("branch")}<b>Changes</b>`; cb.innerHTML = this.openFolder(); return; }
    if (!g) {
      ct.innerHTML = `${ic("folder")}<b>${esc(f.name)}</b>`;
      cb.innerHTML = `<p class="empty">${esc(NOT_REPO.test(this.gitErr) ? "This folder is not a git repository." : this.gitErr || "Reading git")}</p>`;
      return;
    }
    const n = g.changes.length;
    const state = n ? `${n} file${n === 1 ? "" : "s"} changed` : g.ahead ? `${g.ahead} commit${g.ahead === 1 ? "" : "s"} to push` : "Up to date";
    ct.innerHTML = `${ic("branch")}<b>${esc(g.branch)}</b><span>${esc(state)}</span>`;
    const note = this.note ? `<p class="pnote">${esc(this.note)}</p>` : "";
    if (n) {
      cb.innerHTML = `<div class="chg">${g.changes.map((c) => `<div class="cf${this.unfolded.has(c.path) ? " open" : ""}"><button type="button" data-cf="${esc(c.path)}">${ic("chev")}<span>${esc(c.path)}</span><em>${changeCounts(c)}</em></button>`
        + (this.unfolded.has(c.path) ? `<div class="diff">${this.diffs.has(c.path) ? diffRows(this.diffs.get(c.path) || "") || "<div>No difference</div>" : "<div>Reading the diff</div>"}</div>` : "") + `</div>`).join("")}</div>${note}`;
      foot.hidden = false;
      const model = loadedModel();
      foot.innerHTML = `<textarea data-msg aria-label="Commit message" placeholder="${this.drafting ? "Writing a message" : "Commit message"}" spellcheck="false">${esc(this.message)}</textarea>`
        + `<button type="button" class="btn primary" data-commit>${this.busy === "commit" ? "Committing" : "Commit"}</button>`
        + (this.drafted && this.message === this.drafted && model ? `<small>Message written by ${esc(model)}</small>` : "");
      this.commitState();
    } else if (this.committed || (g.ahead && g.remote)) {
      cb.innerHTML = (this.committed ? `<div class="okcard"><p>${ic("check")}Committed <code>${esc(this.committed.hash.slice(0, 7))}</code></p><p>${esc(this.committed.message.split("\n")[0])}</p></div>` : "") + note;
      if (g.remote && (g.ahead > 0 || !g.upstream)) {
        foot.hidden = false;
        foot.innerHTML = `<button type="button" class="btn primary" data-push ${this.busy ? "disabled" : ""}>${this.busy === "push" ? "Pushing" : "Push to origin"}</button>`;
      }
    } else cb.innerHTML = `<p class="empty">No changes</p>${note}`;
  }

  private commitState(): void {
    const b = this.changes?.querySelector<HTMLButtonElement>("[data-commit]");
    if (b) b.disabled = !!this.busy || !this.message.trim();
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

  private clickChanges(e: Event): void {
    const t = e.target as HTMLElement;
    const cf = t.closest<HTMLElement>("[data-cf]");
    if (cf) {
      const p = cf.dataset.cf as string;
      if (this.unfolded.has(p)) { this.unfolded.delete(p); this.draw(); return; }
      this.unfolded.add(p); this.draw();
      if (!this.diffs.has(p)) void this.loadDiff(p).then(() => this.draw());
      return;
    }
    if (t.closest("[data-push]") && !this.busy) {
      this.busy = "push"; this.note = ""; this.draw();
      void this.req<{ report: string }>("POST", `${this.base()}/git/push`)
        .then(() => { this.committed = null; }, (x) => { this.note = errText(x); })
        .finally(() => { this.busy = ""; void this.refresh(); });
      return;
    }
    if (t.closest("[data-commit]") && this.message.trim() && !this.busy) {
      this.busy = "commit"; this.note = ""; this.draw();
      const message = this.message.trim();
      void this.req<{ commit: string }>("POST", `${this.base()}/git/commit`, { message })
        .then((r) => { this.committed = { hash: r.commit, message }; this.message = ""; this.drafted = ""; this.diffs.clear(); this.unfolded.clear(); }, (x) => { this.note = errText(x); })
        .finally(() => { this.busy = ""; void this.refresh(); });
    }
  }
}

/** The one project panel; the chat tells it which folder to show. */
export const project = new Project();
