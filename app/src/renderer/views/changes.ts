// The Changes pane of the right panel: the folder's git. The branch (switch, create) with fetch, pull, push and stash
// behind its "…"; Staged and Changes with their counts, stage, unstage and discard per file or all, each file's diff
// unfolding in place; the history a page at a time, each commit's files and diffs; and the commit box, whose message
// the loaded model drafts. Discarding asks first, in the one dialog.
import type { ChatFolder } from "../../shared/api";
import { confirmDialog, formDialog } from "../dialog";
import { counts, diffRows, errText, esc, hexLoad, ic, type IconName } from "../dom";
import { LETTER, age, branchProblem, commitLabel, splitPath } from "../gitfmt";
import { loadedModel } from "../store";
import { shell } from "./view";

export interface Change { path: string; from: string | null; code: string; added: number | null; removed: number | null }
export interface Git { branch: string; upstream: string | null; ahead: number; behind: number; remote: boolean; head: boolean; staged: Change[]; unstaged: Change[] }
interface Commit { hash: string; short: string; subject: string; body: string; author: string; when: number; unpushed: boolean }
interface CommitFile { path: string; code: string; added: number | null; removed: number | null }
interface Branch { name: string; current: boolean; upstream: string | null; ahead: number; behind: number }
type Side = "staged" | "unstaged";

/** What the pane needs from the project panel around it. */
export interface Host {
  folder(): ChatFolder | null;
  base(): string;
  req<T>(method: string, path: string, body?: unknown, withMachine?: boolean): Promise<T>;
  /** Read the folder again (its tree and its git), after a change. */
  refresh(): Promise<void>;
}

const NOT_REPO = /not a git repository/i;
/** Commits one page of the history reads. */
const PAGE = 50;

const iconBtn = (attrs: string, icon: IconName, label: string): string =>
  `<button type="button" class="icon gi" ${attrs} aria-label="${esc(label)}" title="${esc(label)}">${ic(icon)}</button>`;
const plural = (n: number, one: string, many = `${one}s`): string => `${n} ${n === 1 ? one : many}`;

export class Changes {
  git: Git | null = null;
  private err = "";
  private el: HTMLElement | null = null;
  private view: "changes" | "history" = "changes";
  /** Diffs and unfolded rows by key: "s:" or "u:" and the path for a change, "c:<hash>:" and the path in a commit. */
  private diffs = new Map<string, string>();
  private unfolded = new Set<string>();
  private message = "";
  private drafted = "";
  private revision = 0;
  private drafting = false;
  private committed: { hash: string; message: string } | null = null;
  private busy = "";
  private note = "";
  private commits: Commit[] = [];
  private more = false;
  private opened = "";
  private files = new Map<string, CommitFile[]>();

  constructor(private host: Host) {}

  /** Draw into this pane from now on. */
  bind(el: HTMLElement): void {
    this.el = el;
    el.addEventListener("click", (e) => this.click(e));
    el.addEventListener("input", (e) => { const t = e.target as HTMLTextAreaElement; if (t.dataset.msg !== undefined) { this.message = t.value; this.commitState(); } });
  }

  /** Another folder: forget everything about the last one. */
  reset(): void {
    this.git = null; this.err = ""; this.note = ""; this.view = "changes";
    this.diffs.clear(); this.unfolded.clear(); this.message = ""; this.drafted = ""; this.committed = null;
    this.commits = []; this.more = false; this.opened = ""; this.files.clear();
  }

  /** Every changed path, staged or not, or null when that is not known (no folder, not a repository). */
  paths(): Set<string> | null {
    return this.git ? new Set([...this.git.staged, ...this.git.unstaged].map((c) => c.path)) : null;
  }

  count(): number { return this.paths()?.size ?? 0; }

  /** The changes as a string, to tell when they moved on. */
  private sig(): string {
    const g = this.git;
    return g ? JSON.stringify([g.branch, g.staged, g.unstaged, this.revision]) : "";
  }

  private on(): boolean { return !!this.el?.closest(".pane.on"); }

  /** Read the folder's git again, the open diffs with it, and the history while it shows; the project panel draws. */
  async load(): Promise<void> {
    const before = this.sig();
    try { this.git = await this.host.req<Git>("GET", `${this.host.base()}/git`); this.err = ""; } catch (e) { this.git = null; this.err = errText(e); }
    const g = this.git;
    // Equal line counts can hide a second edit. Keep only immutable commit diffs across refreshes.
    const previous = new Map(this.diffs);
    for (const k of previous.keys()) if (!k.startsWith("c:")) this.diffs.delete(k);
    if (g && this.sig() !== before) {
      // the diffs and the drafted message were for other changes
      if (this.message === this.drafted) this.message = "";
      this.drafted = "";
      if (g.staged.length || g.unstaged.length) this.committed = null;
    }
    if (g && ![...this.unfolded].some((k) => !k.startsWith("c:"))) {
      const first = g.staged[0] ? `s:${g.staged[0].path}` : g.unstaged[0] ? `u:${g.unstaged[0].path}` : "";
      if (first) this.unfolded.add(first);
    }
    await Promise.all([...this.unfolded].filter((k) => !k.startsWith("c:") && this.listed(k) && !this.diffs.has(k)).map((k) => this.loadDiff(k)));
    if ([...this.diffs].some(([k, diff]) => previous.has(k) && previous.get(k) !== diff)) {
      this.revision++;
      if (this.message === this.drafted) this.message = "";
      this.drafted = "";
    }
    if (g && this.view === "history") await this.loadHistory(true);
    if (this.on()) void this.draft();
  }

  private listed(key: string): boolean {
    const g = this.git, path = key.slice(2);
    return !!g && (key[0] === "s" ? g.staged : g.unstaged).some((c) => c.path === path);
  }

  private async loadDiff(key: string): Promise<void> {
    const b = this.host.base();
    let url: string;
    if (key.startsWith("c:")) {
      const [, hash, ...rest] = key.split(":");
      url = `${b}/git/commits/${hash}/diff?path=${encodeURIComponent(rest.join(":"))}`;
    } else url = `${b}/git/diff?path=${encodeURIComponent(key.slice(2))}&staged=${key[0] === "s"}`;
    const r = await this.host.req<{ diff: string }>("GET", url).catch((e) => ({ diff: `@@ ${errText(e)}` }));
    this.diffs.set(key, r.diff);
  }

  /** The history from the newest commit again (as many as were shown), or with `again` false, the next page. */
  private async loadHistory(again: boolean): Promise<void> {
    const skip = again ? 0 : this.commits.length, limit = again ? Math.max(PAGE, this.commits.length) : PAGE;
    try {
      const r = await this.host.req<{ commits: Commit[]; more: boolean }>("GET", `${this.host.base()}/git/commits?skip=${skip}&limit=${limit}`);
      this.commits = again ? r.commits : [...this.commits, ...r.commits];
      this.more = r.more;
    } catch (e) { shell.toast(errText(e)); }
  }

  /** The pane opened Changes: write a commit message for what a commit would take, once. */
  async draft(): Promise<void> {
    const model = loadedModel();
    if (!this.host.folder() || !this.count() || this.message || this.drafting || !model) return;
    this.drafting = true; this.draw();
    const sig = this.sig();
    try {
      const r = await this.host.req<{ message: string }>("POST", `${this.host.base()}/git/message`, { model }, true);
      if (!this.message && this.sig() === sig) { this.message = r.message; this.drafted = r.message; }
    } catch (e) { this.note = errText(e); }
    this.drafting = false; this.draw();
    // the staging moved on while it wrote: write for what a commit takes now
    if (!this.message && this.sig() !== sig && this.on()) void this.draft();
  }

  /** Run one git change, say what went wrong (or, with `done`, that it worked), and read the folder again. */
  private async act(path: string, body?: unknown, done?: string): Promise<boolean> {
    if (this.busy) return false;
    this.busy = path; this.draw();
    try {
      await this.host.req("POST", `${this.host.base()}/git/${path}`, body);
      if (done) shell.toast(done, true);
      return true;
    } catch (e) { shell.toast(errText(e)); return false; } finally { this.busy = ""; await this.host.refresh(); }
  }

  private find(side: Side, path: string): Change | undefined {
    return (side === "staged" ? this.git?.staged : this.git?.unstaged)?.find((c) => c.path === path);
  }

  /** Discard, asked first: a file new to git is deleted, the rest go back to the index. */
  private async discard(files: Change[]): Promise<void> {
    if (!files.length) return;
    const n = files.length, fresh = files.filter((f) => f.code === "U").length, name = splitPath(files[0].path)[1];
    const ask = n === 1 && fresh
      ? { title: `Delete ${name}?`, text: "Git does not track this file yet, so discarding it deletes it. This can't be undone.", yes: "Delete" }
      : { title: n === 1 ? `Discard changes to ${name}?` : `Discard ${plural(n, "change")}?`,
        text: fresh ? `${plural(fresh, "file")} new to git ${fresh === 1 ? "is" : "are"} deleted, and the rest go back to how they were staged or committed. This can't be undone.`
          : "The changes go back to how they were staged or committed. This can't be undone.",
        yes: "Discard" };
    if (await confirmDialog({ ...ask, danger: true })) await this.act("discard", { paths: files.map((f) => f.path) });
  }

  /** The paths to unstage: a staged rename takes the path it came from with it. */
  private unstagePaths(files: Change[]): string[] {
    return files.flatMap((f) => (f.from ? [f.path, f.from] : [f.path]));
  }

  private async commit(): Promise<void> {
    const g = this.git;
    if (!g || !this.message.trim() || this.busy) return;
    const message = this.message.trim(), all = !g.staged.length;
    this.busy = "commit"; this.note = ""; this.draw();
    try {
      const r = await this.host.req<{ commit: string }>("POST", `${this.host.base()}/git/commit`, { message, all });
      this.committed = { hash: r.commit, message }; this.message = ""; this.drafted = "";
      for (const k of [...this.unfolded]) if (!k.startsWith("c:")) this.unfolded.delete(k);
    } catch (x) { this.note = errText(x); }
    this.busy = ""; await this.host.refresh();
  }

  private async push(): Promise<void> {
    if (this.busy) return;
    this.busy = "push"; this.note = ""; this.draw();
    try { await this.host.req("POST", `${this.host.base()}/git/push`); this.committed = null; } catch (x) { this.note = errText(x); }
    this.busy = ""; await this.host.refresh();
  }

  /* ---- the branch menu and the "…" menu: popovers under their button ---- */

  private popup(trigger: HTMLElement, markup: string, width: number, right: boolean, keyboard: boolean): void {
    closeMenus();
    const r = trigger.getBoundingClientRect(), m = document.createElement("div");
    m.className = "ctx gpop";
    m.style.width = `${width}px`;
    m.style.left = `${Math.max(8, Math.min(right ? r.right - width : r.left, innerWidth - width - 8))}px`;
    m.style.top = `${r.bottom + 6}px`;
    m.style.maxHeight = `${innerHeight - r.bottom - 18}px`;
    m.innerHTML = markup;
    document.body.appendChild(m);
    trigger.setAttribute("aria-expanded", "true");
    m.addEventListener("click", (e) => {
      const b = (e.target as HTMLElement).closest<HTMLButtonElement>("button");
      if (!b || b.disabled) return;
      closeMenus();
      void this.pick(b);
    });
    if (keyboard) m.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
  }

  private async branchMenu(trigger: HTMLElement, keyboard: boolean): Promise<void> {
    let b: { local: Branch[]; remote: string[] };
    try { b = await this.host.req("GET", `${this.host.base()}/git/branches`); } catch (e) { shell.toast(errText(e)); return; }
    const names = new Set(b.local.map((x) => x.name));
    const remote = b.remote.filter((r) => !names.has(r.slice(r.indexOf("/") + 1)));
    const sync = (x: Branch) => [x.ahead ? `↑${x.ahead}` : "", x.behind ? `↓${x.behind}` : ""].filter(Boolean).join(" ");
    this.popup(trigger, `<div class="lab">Branches</div>`
      + b.local.map((x) => `<button type="button" data-gsw="${esc(x.name)}"${x.current ? ' aria-current="true"' : ""}>${ic("branch")}<span class="mono">${esc(x.name)}</span><em>${esc(sync(x))}${x.current ? ic("check") : ""}</em></button>`).join("")
      + (remote.length ? `<div class="lab">Remote</div>${remote.map((r) => `<button type="button" data-gsw="${esc(r)}">${ic("cloud")}<span class="mono">${esc(r)}</span></button>`).join("")}` : "")
      + `<button type="button" data-gnew>${ic("plus")}<span>New branch</span></button>`, 280, false, keyboard);
  }

  private moreMenu(trigger: HTMLElement, keyboard: boolean): void {
    const g = this.git;
    if (!g) return;
    const n = (k: number) => (k ? `<em>${k}</em>` : "");
    this.popup(trigger, `<button type="button" data-gfetch${g.remote ? "" : " disabled"}>${ic("cloud")}<span>Fetch</span></button>`
      + `<button type="button" data-gpull${g.upstream ? "" : " disabled"}>${ic("pull")}<span>Pull</span>${n(g.behind)}</button>`
      + `<button type="button" data-gpush${g.remote && g.head ? "" : " disabled"}>${ic("up")}<span>Push</span>${n(g.ahead)}</button>`
      + `<button type="button" data-gstash${this.count() ? "" : " disabled"}>${ic("archive")}<span>Stash changes</span></button>`, 220, true, keyboard);
  }

  private async pick(b: HTMLElement): Promise<void> {
    if (b.dataset.gsw !== undefined) { await this.switchTo(b.dataset.gsw); return; }
    if (b.hasAttribute("data-gnew")) { await this.newBranch(null); return; }
    if (b.hasAttribute("data-gfetch")) await this.act("fetch", undefined, "Fetched");
    else if (b.hasAttribute("data-gpull")) await this.act("pull", undefined, "Pulled");
    else if (b.hasAttribute("data-gpush")) await this.act("push", undefined, `Pushed ${this.git?.branch ?? ""}`);
    else if (b.hasAttribute("data-gstash")) await this.act("stash", undefined, "Stashed every change");
  }

  private async switchTo(name: string): Promise<void> {
    const g = this.git;
    if (!g || name === g.branch) return;
    const n = this.count();
    if (n && !(await confirmDialog({ title: `Switch to ${name}?`, text: `${plural(n, "changed file")} ${n === 1 ? "comes" : "come"} along to ${name}.`, yes: "Switch" }))) return;
    await this.act("switch", { branch: name }, `Switched to ${name}`);
  }

  /** A new branch from HEAD, or from a commit of the history; it becomes the current branch. */
  private async newBranch(from: Commit | null): Promise<void> {
    const v = await formDialog({
      title: from ? `New branch from ${from.short}` : "New branch",
      text: `It starts from ${from ? `"${from.subject}"` : this.git?.branch ?? "here"} and becomes the current branch.`,
      fields: [{ name: "name", label: "Name", mono: true, placeholder: "topic" }], yes: "Create", check: (x) => branchProblem(x.name),
    });
    if (!v) return;
    if (await this.act("switch", { branch: v.name, create: true, start: from?.hash ?? null }, `Created ${v.name}`) && from) { this.view = "changes"; this.draw(); }
  }

  private async undo(c: Commit): Promise<void> {
    if (!(await confirmDialog({ title: "Undo this commit?", text: `"${c.subject}" comes off ${this.git?.branch ?? "the branch"}. Its changes stay, staged.`, yes: "Undo commit" }))) return;
    if (await this.act("undo")) {
      if (!this.message) this.message = c.body ? `${c.subject}\n\n${c.body}` : c.subject;
      this.view = "changes"; this.draw();
    }
  }

  private async toggleCommit(hash: string): Promise<void> {
    this.opened = this.opened === hash ? "" : hash;
    this.draw();
    if (this.opened && !this.files.has(hash)) {
      try {
        const r = await this.host.req<{ files: CommitFile[] }>("GET", `${this.host.base()}/git/commits/${hash}`);
        this.files.set(hash, r.files);
      } catch (e) { shell.toast(errText(e)); this.opened = ""; }
      this.draw();
    }
  }

  private async toggleDiff(key: string): Promise<void> {
    if (this.unfolded.has(key)) { this.unfolded.delete(key); this.draw(); return; }
    this.unfolded.add(key); this.draw();
    if (!this.diffs.has(key)) { await this.loadDiff(key); this.draw(); }
  }

  private click(e: Event): void {
    const t = e.target as HTMLElement, g = this.git;
    const menu = t.closest<HTMLElement>("[data-gmenu]");
    if (menu) {
      // the document's click would close the menu this opens
      e.stopPropagation();
      if (menu.getAttribute("aria-expanded") === "true") { closeMenus(); return; }
      const keyboard = (e as MouseEvent).detail === 0;
      if (menu.dataset.gmenu === "branch") void this.branchMenu(menu, keyboard); else this.moreMenu(menu, keyboard);
      return;
    }
    if (t.closest("[data-gview]")) {
      this.view = this.view === "changes" ? "history" : "changes";
      this.draw();
      if (this.view === "history") void this.loadHistory(true).then(() => this.draw());
      return;
    }
    if (t.closest("[data-grefresh]")) { void this.host.refresh(); return; }
    const cf = t.closest<HTMLElement>("[data-cf]");
    if (cf) { void this.toggleDiff(cf.dataset.cf as string); return; }
    if (!g) return;
    const st = t.closest<HTMLElement>("[data-gst]"), un = t.closest<HTMLElement>("[data-gun]"), dis = t.closest<HTMLElement>("[data-gdis]");
    if (st) { void this.act("stage", { paths: [st.dataset.gst] }); return; }
    if (un) { const c = this.find("staged", un.dataset.gun as string); if (c) void this.act("unstage", { paths: this.unstagePaths([c]) }); return; }
    if (dis) { const c = this.find("unstaged", dis.dataset.gdis as string); if (c) void this.discard([c]); return; }
    if (t.closest("[data-gstall]")) { void this.act("stage", { paths: g.unstaged.map((c) => c.path) }); return; }
    if (t.closest("[data-gunall]")) { void this.act("unstage", { paths: this.unstagePaths(g.staged) }); return; }
    if (t.closest("[data-gdisall]")) { void this.discard(g.unstaged); return; }
    const gc = t.closest<HTMLElement>("[data-gc]");
    if (gc) { void this.toggleCommit(gc.dataset.gc as string); return; }
    if (t.closest("[data-gmore]")) { void this.loadHistory(false).then(() => this.draw()); return; }
    const c = this.commits.find((x) => x.hash === this.opened);
    if (c && t.closest("[data-gcopy]")) { void navigator.clipboard.writeText(c.hash).then(() => shell.toast("Copied the hash", true), (x) => shell.toast(errText(x))); return; }
    if (c && t.closest("[data-gundo]")) { void this.undo(c); return; }
    if (c && t.closest("[data-gfrom]")) { void this.newBranch(c); return; }
    if (t.closest("[data-push]")) { void this.push(); return; }
    if (t.closest("[data-commit]")) void this.commit();
  }

  /* ---- drawing ---- */

  private diffBlock(key: string): string {
    return `<div class="diff">${this.diffs.has(key) ? diffRows(this.diffs.get(key) || "") || "<div>No difference</div>" : `<div>${hexLoad(13)} Reading the diff</div>`}</div>`;
  }

  private fileRow(key: string, path: string, code: string, added: number | null, removed: number | null, acts: string, title = path): string {
    const open = this.unfolded.has(key), [dir, name] = splitPath(path);
    return `<div class="cf${open ? " open" : ""}"><div class="cfh"><button type="button" class="cft" data-cf="${esc(key)}" title="${esc(title)}">${ic("chev")}`
      + `<i class="gl ${esc(code)}" title="${esc(LETTER[code] ?? code)}">${esc(code)}</i><span><span class="fdir">${esc(dir)}</span>${esc(name)}</span>`
      + `<em>${added == null ? "" : counts(added, removed ?? 0)}</em></button>${acts ? `<span class="cfa">${acts}</span>` : ""}</div>${open ? this.diffBlock(key) : ""}</div>`;
  }

  private changeRow(c: Change, side: Side): string {
    const p = esc(c.path);
    const acts = side === "staged" ? iconBtn(`data-gun="${p}"`, "min", `Unstage ${c.path}`)
      : iconBtn(`data-gdis="${p}"`, "undo", c.code === "U" ? `Delete ${c.path}` : `Discard changes to ${c.path}`) + iconBtn(`data-gst="${p}"`, "plus", `Stage ${c.path}`);
    return this.fileRow(`${side[0]}:${c.path}`, c.path, c.code, c.added, c.removed, acts, c.from ? `${c.from} → ${c.path}` : c.path);
  }

  private section(title: string, n: number, acts: string): string {
    return `<div class="gsec"><b>${title}</b><span>${n}</span><span class="gacts">${acts}</span></div>`;
  }

  private commitRow(c: Commit, i: number): string {
    const open = this.opened === c.hash, g = this.git as Git;
    const head = `<button type="button" class="gct" data-gc="${esc(c.hash)}" aria-expanded="${open}"><span class="gs">${esc(c.subject)}</span>`
      + `<span class="gm"><code>${esc(c.short)}</code><span>${esc(c.author)}</span><span>${esc(age(c.when))}</span>${c.unpushed ? '<span class="gnp">Not pushed</span>' : ""}</span></button>`;
    if (!open) return `<div class="gc">${head}</div>`;
    const files = this.files.get(c.hash);
    const undo = i === 0 && (c.unpushed || !g.remote);
    return `<div class="gc open">${head}<div class="gcd">${c.body ? `<p class="gbody">${esc(c.body)}</p>` : ""}`
      + `<div class="chg">${files ? files.map((f) => this.fileRow(`c:${c.hash}:${f.path}`, f.path, f.code, f.added, f.removed, "")).join("") || '<p class="gwait">No files of this folder</p>' : `<p class="gwait">${hexLoad(13)} Reading the commit</p>`}</div>`
      + `<div class="gcacts">${iconBtn("data-gcopy", "copy", "Copy the hash")}${undo ? `<button type="button" class="glink" data-gundo>${ic("undo")}Undo commit</button>` : ""}<button type="button" class="glink" data-gfrom>${ic("branch")}Branch from here</button></div></div></div>`;
  }

  draw(): void {
    const el = this.el;
    if (!el) return;
    const ct = el.querySelector(".t") as HTMLElement, cb = el.querySelector(".pbody") as HTMLElement, foot = el.querySelector(".pfoot") as HTMLElement;
    const f = this.host.folder(), g = this.git;
    foot.hidden = true;
    if (!f) { ct.innerHTML = `${ic("branch")}<b>Changes</b>`; cb.innerHTML = `<p class="empty">Pick the chat's folder first</p>`; return; }
    if (!g) {
      ct.innerHTML = `${ic("folder")}<b>${esc(f.name)}</b>`;
      cb.innerHTML = this.err ? `<p class="empty">${esc(NOT_REPO.test(this.err) ? "This folder is not a git repository." : this.err)}</p>` : `<div class="empty loading">${hexLoad(28)}<span>Reading git</span></div>`;
      return;
    }
    const history = this.view === "history";
    const sync = [g.ahead ? `<span title="${plural(g.ahead, "commit")} to push">↑${g.ahead}</span>` : "", g.behind ? `<span title="${plural(g.behind, "commit")} to pull">↓${g.behind}</span>` : ""].join("");
    ct.innerHTML = `<button type="button" class="gbr" data-gmenu="branch" aria-haspopup="true" aria-expanded="false" title="${esc(g.upstream ? `Tracking ${g.upstream}` : "Switch branch")}">${ic("branch")}<b>${esc(g.branch)}</b>${ic("chev", "dn")}</button>`
      + (sync ? `<span class="gsync">${sync}</span>` : "")
      + `<span class="fgrp">${iconBtn(`data-gview aria-pressed="${history}"`, "clock", history ? "Show the changes" : "Show the history")}${iconBtn("data-grefresh", "redo", "Refresh")}`
      + `<button type="button" class="icon gi" data-gmenu="more" aria-haspopup="true" aria-expanded="false" aria-label="More git actions" title="More">${ic("dots")}</button></span>`;
    const note = this.note ? `<p class="pnote">${esc(this.note)}</p>` : "";
    if (history) {
      cb.innerHTML = this.commits.length
        ? `<div class="ghist">${this.commits.map((c, i) => this.commitRow(c, i)).join("")}</div>${this.more ? '<button type="button" class="glink gmore" data-gmore>Older commits</button>' : ""}`
        : (g.head ? `<div class="empty loading">${hexLoad(28)}<span>Reading the history</span></div>` : `<p class="empty">No commits yet</p>`);
      return;
    }
    const n = this.count();
    if (n) {
      cb.innerHTML = (g.staged.length ? this.section("Staged", g.staged.length, iconBtn("data-gunall", "min", "Unstage all")) + `<div class="chg">${g.staged.map((c) => this.changeRow(c, "staged")).join("")}</div>` : "")
        + (g.unstaged.length ? this.section("Changes", g.unstaged.length, iconBtn("data-gdisall", "undo", "Discard all") + iconBtn("data-gstall", "plus", "Stage all")) + `<div class="chg">${g.unstaged.map((c) => this.changeRow(c, "unstaged")).join("")}</div>` : "")
        + note;
      foot.hidden = false;
      const model = loadedModel();
      foot.innerHTML = `<textarea data-msg aria-label="Commit message" placeholder="${this.drafting ? "Writing a message" : "Commit message"}" spellcheck="false">${esc(this.message)}</textarea>`
        + `<button type="button" class="btn primary" data-commit>${this.busy === "commit" ? `${hexLoad(13)}Committing` : esc(commitLabel(g.staged.length))}</button>`
        + (this.drafted && this.message === this.drafted && model ? `<small>Message written by ${esc(model)}</small>` : "");
      this.commitState();
    } else if (this.committed || (g.ahead && g.remote)) {
      cb.innerHTML = (this.committed ? `<div class="okcard"><p>${ic("check")}Committed <code>${esc(this.committed.hash.slice(0, 7))}</code></p><p>${esc(this.committed.message.split("\n")[0])}</p></div>` : "") + note;
      if (g.remote && (g.ahead > 0 || !g.upstream)) {
        foot.hidden = false;
        foot.innerHTML = `<button type="button" class="btn primary" data-push ${this.busy ? "disabled" : ""}>${this.busy === "push" ? `${hexLoad(13)}Pushing` : "Push to origin"}</button>`;
      }
    } else cb.innerHTML = `<p class="empty">No changes</p>${note}`;
  }

  private commitState(): void {
    const b = this.el?.querySelector<HTMLButtonElement>("[data-commit]");
    if (b) b.disabled = !!this.busy || !this.message.trim();
  }
}

/** Close any popover menu (a chat's ⋯ menu included: one menu shows at a time). */
export function closeMenus(): void {
  document.querySelector(".ctx")?.remove();
  document.querySelectorAll("[data-cmenu][aria-expanded=true], [data-gmenu][aria-expanded=true]").forEach((b) => b.setAttribute("aria-expanded", "false"));
}
