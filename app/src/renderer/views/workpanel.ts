// The panel beside a chat in a folder: the folder's files, and its git changes with a diff and a commit.
import type { ChatFolder } from "../../shared/api";
import { diffLines, errText, esc, html, ICON } from "../dom";
import { reqOn, S } from "../store";
import { rules, type Rules } from "../work";

interface Entry { path: string; dir: boolean }
interface Change { path: string; code: string; added: number | null; removed: number | null }
interface Git { branch: string; upstream: string | null; ahead: number; behind: number; remote: boolean; changes: Change[] }

/** The letter a changed file shows: M modified, A added, D deleted, U untracked, R renamed. */
export function changeMark(code: string): string {
  if (code === "??") return "U";
  const c = code.replace(/ /g, "");
  return c.includes("D") ? "D" : c.includes("A") ? "A" : c.includes("R") ? "R" : "M";
}

export class WorkPanel {
  private folder: ChatFolder | null = null;
  private entries = new Map<string, Entry[]>();
  private open = new Set<string>([""]);
  private git: Git | null = null;
  private gitErr = "";
  private diff: { path: string; text: string } | null = null;
  private message = "";
  private busy: "" | "commit" | "push" = "";
  private showUntracked = false;
  private note = "";

  constructor(private readonly el: HTMLElement) {
    el.addEventListener("click", (e) => this.click(e));
    el.addEventListener("input", (e) => { const t = e.target as HTMLTextAreaElement; if (t.dataset.msg !== undefined) { this.message = t.value; this.commitState(); } });
  }

  private base(): string { return `/m/v1/folders/${encodeURIComponent((this.folder as ChatFolder).id)}`; }
  private req<T>(method: string, path: string, body?: unknown): Promise<T> { return reqOn<T>((this.folder as ChatFolder).machine, method, path, body); }

  /** Show `f` (or nothing for a chat without a folder) and read it again. */
  async show(f: ChatFolder | null): Promise<void> {
    if (f?.id !== this.folder?.id || f?.machine !== this.folder?.machine) {
      this.entries.clear(); this.open = new Set([""]); this.diff = null; this.git = null; this.note = "";
    }
    this.folder = f;
    this.el.hidden = !f;
    await this.refresh();
  }

  async refresh(): Promise<void> {
    if (!this.folder) return;
    await Promise.all([...this.open].map((p) => this.loadDir(p)));
    try { this.git = await this.req<Git>("GET", `${this.base()}/git`); this.gitErr = ""; } catch (e) { this.git = null; this.gitErr = errText(e); }
    const f = (await this.req<{ folders: ({ id: string } & Rules)[] }>("GET", "/m/v1/folders").catch(() => ({ folders: [] }))).folders.find((x) => x.id === this.folder?.id);
    if (f) rules.set(f.id, { auto_edit: f.auto_edit, allow: f.allow });
    if (this.diff && !this.git?.changes.some((c) => c.path === this.diff?.path)) this.diff = null;
    this.draw();
  }

  private async loadDir(p: string): Promise<void> {
    const r = await this.req<{ entries: Entry[] }>("GET", `${this.base()}/tree?path=${encodeURIComponent(p)}&depth=1`).catch(() => ({ entries: [] as Entry[] }));
    this.entries.set(p, r.entries);
  }

  private treeRows(dir: string, depth: number): string {
    const marks = new Map((this.git?.changes || []).map((c) => [c.path, changeMark(c.code)]));
    return (this.entries.get(dir) || []).map((e) => {
      const name = e.path.split("/").pop() || e.path;
      const mark = e.dir ? "" : marks.get(e.path) || "";
      const row = `<div class="fr${this.diff?.path === e.path ? " on" : ""}" style="padding-left:${8 + depth * 14}px" ${e.dir ? `data-dir="${esc(e.path)}"` : mark ? `data-diff="${esc(e.path)}"` : ""}><span class="fi">${e.dir ? ICON.folder : ICON.doc}</span><span class="fn">${esc(name)}</span>${mark ? `<span class="mk">${mark}</span>` : ""}</div>`;
      return row + (e.dir && this.open.has(e.path) ? this.treeRows(e.path, depth + 1) : "");
    }).join("");
  }

  private draw(): void {
    const f = this.folder;
    if (!f) return;
    const machine = S.machines.find((m) => m.id === f.machine)?.name || "another machine";
    const g = this.git;
    let h = `<div class="lbl">Files <span class="dim">${esc(f.name)}</span></div><div class="tree">${this.treeRows("", 0) || '<div class="note">Empty folder</div>'}</div>`;
    h += `<div class="lbl">Git ${g ? `<span class="dim">${esc(g.branch)}${g.ahead ? ` · ${g.ahead} ahead` : ""}${g.behind ? ` · ${g.behind} behind` : ""}</span>` : ""}</div>`;
    if (!g) h += `<p class="note">${esc(this.gitErr.includes("not a git repository") ? "Not a git repository." : this.gitErr || "Reading git...")}</p>`;
    else {
      const row = (c: Change) => `<div class="gr${this.diff?.path === c.path ? " on" : ""}" data-diff="${esc(c.path)}"><span class="fi">${ICON.branch}</span><span class="fn" title="${esc(c.path)}">${esc(c.path)}</span><span class="nums">${c.added != null ? `<b class="add">+${c.added}</b> <b class="del">−${c.removed}</b>` : esc(changeMark(c.code))}</span></div>`;
      // changes to tracked files first; new files the repository does not know fold under one row
      const tracked = g.changes.filter((c) => c.code !== "??"), untracked = g.changes.filter((c) => c.code === "??");
      h += tracked.map(row).join("");
      if (untracked.length) h += `<div class="gr" data-untracked><span class="fi">${this.showUntracked ? ICON.up : ICON.down}</span><span class="fn">Untracked (${untracked.length})</span></div>` + (this.showUntracked ? untracked.map(row).join("") : "");
      if (!g.changes.length) h += `<p class="note">No changes.</p>`;
      if (this.diff) h += `<div class="cc"><div class="cch"><span>${esc(this.diff.path)}</span></div><pre>${diffLines(this.diff.text) || "no difference"}</pre></div>`;
      const push = g.remote && (g.ahead > 0 || !g.upstream) ? `<button type="button" class="btn${g.changes.length ? " q" : ""}" data-push ${this.busy ? "disabled" : ""}>${this.busy === "push" ? "Pushing..." : g.upstream ? "Push" : "Push and track origin"}</button>` : "";
      if (g.changes.length) h += `<div class="cmsg"><textarea data-msg rows="3" placeholder="Commit message" spellcheck="false">${esc(this.message)}</textarea></div>`;
      if (g.changes.length || push) h += `<div class="act">${g.changes.length ? `<button type="button" class="btn" data-commit>${this.busy === "commit" ? "Committing..." : "Commit"}</button>` : ""}${push}</div>`;
    }
    if (this.note) h += `<p class="note">${esc(this.note)}</p>`;
    const r = rules.get(f.id) ?? { auto_edit: false, allow: [] };
    h += `<div class="lbl">Approvals</div><p class="note">${r.auto_edit ? "Edits apply without asking." : "Edits ask first."}</p><div class="act"><button type="button" class="btn q" data-autoedit>${r.auto_edit ? "Ask before edits" : "Apply edits without asking"}</button></div>`
      + (r.allow.length ? r.allow.map((c, i) => `<div class="gr" style="cursor:default"><span class="fi">${ICON.run}</span><span class="fn">${esc(c)}</span><span class="nums"><button type="button" class="btn q" data-unallow="${i}">Remove</button></span></div>`).join("") : `<p class="note">Commands always ask. "Always allow" on a command adds it here.</p>`);
    h += `<p class="note wfoot">Git runs as you on ${esc(machine)}, with your identity and keys.</p>`;
    html(this.el, h);
    this.commitState();
  }

  private async setRules(change: Partial<Rules>): Promise<void> {
    try {
      const f = await this.req<{ id: string } & Rules>("PATCH", this.base(), change);
      rules.set(f.id, { auto_edit: f.auto_edit, allow: f.allow });
      this.onRules();
    } catch (e) { this.note = errText(e); }
    this.draw();
  }

  /** Called after the rules change, so the chat can redraw what shows them. */
  onRules: () => void = () => {};

  private commitState(): void {
    const b = this.el.querySelector<HTMLButtonElement>("[data-commit]");
    if (b) b.disabled = !!this.busy || !this.message.trim();
  }

  private click(e: Event): void {
    const t = e.target as HTMLElement;
    const d = t.closest<HTMLElement>("[data-dir]");
    if (d) {
      const p = d.dataset.dir as string;
      if (this.open.has(p)) { this.open.delete(p); this.draw(); } else { this.open.add(p); void this.loadDir(p).then(() => this.draw()); }
      return;
    }
    const df = t.closest<HTMLElement>("[data-diff]");
    if (df) {
      const p = df.dataset.diff as string;
      if (this.diff?.path === p) { this.diff = null; this.draw(); return; }
      void this.req<{ diff: string }>("GET", `${this.base()}/git/diff?path=${encodeURIComponent(p)}`).then((r) => { this.diff = { path: p, text: r.diff }; this.draw(); }, (x) => { this.note = errText(x); this.draw(); });
      return;
    }
    const ae = t.closest<HTMLElement>("[data-autoedit]");
    if (ae) {
      const r = rules.get(this.folder?.id ?? "") ?? { auto_edit: false, allow: [] };
      // turning edits loose takes a second click on the same button
      if (!r.auto_edit && !ae.dataset.armed) { ae.dataset.armed = "1"; ae.textContent = "Apply edits without asking?"; return; }
      void this.setRules({ auto_edit: !r.auto_edit });
      return;
    }
    const un = t.closest<HTMLElement>("[data-unallow]");
    if (un) {
      const allow = (rules.get(this.folder?.id ?? "")?.allow ?? []).filter((_, i) => i !== Number(un.dataset.unallow));
      void this.setRules({ allow });
      return;
    }
    if (t.closest("[data-untracked]")) { this.showUntracked = !this.showUntracked; this.draw(); return; }
    if (t.closest("[data-push]") && !this.busy) {
      this.busy = "push"; this.draw();
      void this.req<{ report: string }>("POST", `${this.base()}/git/push`)
        .then(() => { this.note = `Pushed ${this.git?.branch ?? ""}.`; }, (x) => { this.note = errText(x); })
        .finally(() => { this.busy = ""; void this.refresh(); });
      return;
    }
    if (t.closest("[data-commit]") && this.message.trim() && !this.busy) {
      this.busy = "commit"; this.draw();
      void this.req<{ commit: string }>("POST", `${this.base()}/git/commit`, { message: this.message.trim() })
        .then((r) => { this.note = `Committed ${r.commit}.`; this.message = ""; this.diff = null; }, (x) => { this.note = errText(x); })
        .finally(() => { this.busy = ""; void this.refresh(); });
    }
  }
}
