// One conversation pane: the messages and the composer. The conversation itself lives in the agent (a Rust binary),
// which streams the model's reply, runs the tools and keeps the chat; this pane sends questions, decisions and stops,
// and draws the patches of turns the agent sends back. The chat and Salty's panel each hold one.
import type { AgentEvent, ToolCall } from "../shared/api";
import { counts, diffRows, esc, ic, lightbox, num } from "./dom";
import { render, split } from "./markdown";
import { rowFor, type AgentKind, type Mode } from "./rows";
import { usedTokens, type Attachment, type Turn } from "./turns";
import { bestHeading, plainLine } from "./salty";
import { api, loadedModel, modelComing, S } from "./store";
import { modelEntry } from "./entry";
import { shell } from "./views/view";

export interface ConvoOptions {
  /** The agent the next question goes to. */
  kind: () => AgentKind;
  /** The composer's attach button, mode picker and thinking switch (the chat has them; Salty does not). */
  tools?: boolean;
  /** How edits and commands go in this chat, and a change to it from the picker. */
  mode?: () => Mode;
  setMode?: (m: Mode) => void;
  /** The conversation's id in the agent, made on the first question. */
  ensureChat: () => Promise<string>;
  /** Without a loaded model, answer from the docs (Salty's book mode). */
  book?: boolean;
  placeholder: () => string;
  /** Markup shown while the conversation is empty. */
  empty: () => string;
  /** Called when a turn starts or ends, so the owner can redraw what depends on it. */
  changed?: () => void;
  /** Start a new conversation from these turns (Branch from here); without it the action is not offered. */
  branch?: (turns: Turn[]) => void;
  /** The model wrote the chat's title. */
  titled?: (title: string) => void;
  /** Whether the next reply shows its speed large (the first reply ever); `spoke` is told once it has. */
  speed?: () => boolean;
  spoke?: () => void;
  /** The paths git lists as changed in the chat's folder, or null when that is not known (no folder, no repository). */
  uncommitted?: () => Set<string> | null;
  /** Open the Changes panel, from a files-changed card. */
  review?: () => void;
}

const MODES: Record<Mode, { icon: "hand" | "bolt"; name: string; says: string }> = {
  ask: { icon: "hand", name: "Ask for edits", says: "Edits and commands wait for your OK" },
  auto: { icon: "bolt", name: "Auto", says: "Edits and commands run, and git keeps every change" },
};

export class Convo {
  turns: Turn[] = [];
  streaming = false;
  think = true;
  /** The conversation in the agent that this pane shows. */
  chatId: string | null = null;
  // step groups the user folded by hand, by turn index
  private foldWork = new Set<number>();
  // steps opened to show their diff or output, by call id
  private openRows = new Set<string>();
  // thinking sections the user opened, by turn index
  private thinkOpen = new Set<number>();
  private readonly scroller: HTMLElement;
  private readonly thread: HTMLElement;
  private readonly ta: HTMLTextAreaElement;
  private readonly sendBtn: HTMLButtonElement;
  private readonly left: HTMLElement;
  private readonly note: HTMLElement;
  private readonly queuedEl: HTMLElement;
  private readonly att: HTMLElement;
  private readonly picker: HTMLInputElement;
  // files pasted, dropped or picked, sent with the next question
  private attached: Attachment[] = [];
  private frame = 0;
  // the markup each message was last drawn with, so a redraw replaces only the messages that changed
  private drawn: string[] = [];
  // the user message being edited in place, by turn index
  private editing = -1;
  private idlers: (() => void)[] = [];
  // a question typed while a reply streams, sent when it ends
  private queued: { text: string; files: Attachment[] } | null = null;
  private modeOpen = false;

  constructor(readonly root: HTMLElement, private readonly opts: ConvoOptions) {
    root.innerHTML = `<div class="${opts.tools ? "scroll" : "pbody"}"><div class="thread"></div></div>`
      + `<div class="comp"><div class="box"><div class="queued" hidden></div><div class="atts"></div><textarea rows="1" aria-label="Message"></textarea>`
      + `<div class="row"><div class="left"></div><span class="cnote"></span><button type="button" class="send" aria-label="Send"></button></div></div>`
      + `<input type="file" multiple hidden></div>`;
    this.scroller = root.firstElementChild as HTMLElement;
    this.thread = root.querySelector(".thread") as HTMLElement;
    this.ta = root.querySelector("textarea") as HTMLTextAreaElement;
    this.sendBtn = root.querySelector(".send") as HTMLButtonElement;
    this.left = root.querySelector(".left") as HTMLElement;
    this.note = root.querySelector(".cnote") as HTMLElement;
    this.queuedEl = root.querySelector(".queued") as HTMLElement;
    this.att = root.querySelector(".atts") as HTMLElement;
    this.picker = root.querySelector("input[type=file]") as HTMLInputElement;
    this.ta.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        // with the composer empty, Enter answers a held action
        if (!this.ta.value.trim() && this.decideKey(true)) return;
        void this.send();
      } else if (e.key === "Escape") {
        // Escape skips a held action first; otherwise it stops the reply
        if (this.decideKey(false)) e.preventDefault();
        else if (this.streaming) { e.preventDefault(); this.stop(); }
      }
    });
    this.thread.addEventListener("keydown", (e) => {
      if (!(e.target as HTMLElement).closest(".me.ed textarea")) return;
      const i = this.editing;
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); this.act("resend", i); }
      else if (e.key === "Escape") { e.preventDefault(); this.act("cancel", i); }
    });
    root.addEventListener("keydown", (e) => {
      // Enter applies and Escape skips a held action wherever the focus is in this pane, except in a text field
      if ((e.target as HTMLElement).closest("textarea, input")) return;
      if (e.key === "Enter" && this.decideKey(true)) e.preventDefault();
      else if (e.key === "Escape" && this.decideKey(false)) e.preventDefault();
    });
    this.ta.addEventListener("input", () => { this.resize(); this.sendState(); });
    this.ta.addEventListener("paste", (e) => {
      const files = [...(e.clipboardData?.files || [])];
      if (files.length) { e.preventDefault(); void this.attach(files); }
    });
    root.addEventListener("dragover", (e) => { if (e.dataTransfer?.types.includes("Files")) { e.preventDefault(); root.classList.add("drop"); } });
    root.addEventListener("dragleave", (e) => { if (!root.contains(e.relatedTarget as Node)) root.classList.remove("drop"); });
    root.addEventListener("drop", (e) => {
      root.classList.remove("drop");
      const files = [...(e.dataTransfer?.files || [])];
      if (files.length) { e.preventDefault(); void this.attach(files); }
    });
    this.picker.addEventListener("change", () => { const files = [...(this.picker.files || [])]; this.picker.value = ""; if (files.length) void this.attach(files); });
    this.att.addEventListener("click", (e) => {
      const x = (e.target as HTMLElement).closest<HTMLElement>("[data-unattach]");
      if (x) { this.attached.splice(Number(x.dataset.unattach), 1); this.drawAttached(); }
    });
    this.sendBtn.addEventListener("click", () => (this.streaming ? this.stop() : void this.send()));
    this.left.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      if (t.closest("[data-clip]")) { this.picker.click(); return; }
      if (t.closest("[data-think]")) { this.think = !this.think; this.chrome(); return; }
      if (t.closest("[data-mode]")) { this.modeOpen = !this.modeOpen; this.chrome(); return; }
      const m = t.closest<HTMLElement>("[data-m]");
      if (m) { this.modeOpen = false; this.opts.setMode?.(m.dataset.m as Mode); this.chrome(); }
    });
    document.addEventListener("click", (e) => {
      if (this.modeOpen && !(e.target as HTMLElement).closest(".modew")) { this.modeOpen = false; this.chrome(); }
    });
    this.thread.addEventListener("click", (e) => this.click(e));
    api.agent.onEvent((ev) => this.onEvent(ev));
    this.chrome();
    this.draw();
  }

  private click(e: MouseEvent): void {
    const t = e.target as HTMLElement;
    const copy = t.closest<HTMLElement>("[data-copy]");
    if (copy) {
      const pre = copy.closest(".cfg")?.querySelector("pre");
      void navigator.clipboard.writeText(pre?.dataset.raw ?? pre?.textContent ?? "");
      copy.textContent = "Copied"; setTimeout(() => { copy.textContent = "Copy"; }, 1200);
      return;
    }
    if (t.closest("[data-entry]")) {
      const pre = t.closest(".cfg")?.querySelector("pre");
      const entry = modelEntry(pre?.dataset.raw ?? pre?.textContent ?? "");
      if (entry) shell.go("settings", { entry });
      return;
    }
    const shot = t.closest<HTMLElement>(".shot");
    if (shot) { lightbox((shot.querySelector("img") as HTMLImageElement).src); return; }
    if (t.closest("[data-review]")) { this.opts.review?.(); return; }
    const g = t.closest<HTMLElement>("[data-fold]");
    if (g) { const i = Number(g.dataset.fold); if (this.foldWork.has(i)) this.foldWork.delete(i); else this.foldWork.add(i); this.draw(); return; }
    const th = t.closest<HTMLElement>("[data-thought]");
    if (th) { const i = Number(th.dataset.thought); if (this.thinkOpen.has(i)) this.thinkOpen.delete(i); else this.thinkOpen.add(i); this.draw(); return; }
    const row = t.closest<HTMLButtonElement>("[data-row]");
    if (row && !row.disabled) { const id = row.dataset.row as string; if (this.openRows.has(id)) this.openRows.delete(id); else this.openRows.add(id); this.draw(); return; }
    const doc = t.closest<HTMLElement>("[data-doc]");
    if (doc) { void this.openDoc(doc.dataset.doc as string, doc.dataset.heading as string); return; }
    const act = t.closest<HTMLElement>("[data-act]");
    if (act) { this.act(act.dataset.act as string, Number(act.dataset.i)); return; }
    const dec = t.closest<HTMLElement>("[data-decide]");
    if (dec) { this.decide(dec.dataset.decide as string, dec.dataset.approve !== undefined); return; }
    const ext = t.closest<HTMLAnchorElement>("a[data-ext]");
    if (ext) e.preventDefault();
  }

  /** What the agent says about the conversation shown here. */
  private onEvent(ev: AgentEvent): void {
    if (ev.type === "folders" || ev.chat !== this.chatId) return;
    if (ev.type === "turns") {
      if (ev.from > this.turns.length || ev.from + ev.turns.length < ev.len) {
        // a patch arrived for turns this pane never saw: take the conversation whole
        const id = this.chatId;
        void (api.agent.request("GET", `/a/v1/chats/${id}`) as Promise<{ turns: Turn[] }>).then((c) => {
          if (id !== this.chatId) return;
          this.turns.length = 0;
          this.turns.push(...c.turns);
          this.schedule();
        }, () => {});
        return;
      }
      this.turns.length = Math.min(this.turns.length, ev.from);
      this.turns.push(...(ev.turns as Turn[]));
      this.turns.length = ev.len;
      // the first reply's speed is on screen once it is final
      if (this.turns.some((t) => t.speed?.done)) this.opts.spoke?.();
      this.schedule();
    } else if (ev.type === "status") {
      const was = this.streaming;
      this.streaming = ev.streaming;
      // a question typed during the reply is settled first: it goes, or (after a stop) returns to the composer
      if (was && !ev.streaming) this.ended(ev.stopped);
      this.chrome(); this.draw(); this.opts.changed?.();
    } else {
      this.opts.titled?.(ev.title);
    }
  }

  /** A reply ended: whoever waited for it is told, and a question typed meanwhile goes, unless the reply was stopped. */
  private ended(stopped: boolean): void {
    this.idlers.splice(0).forEach((r) => r());
    const next = this.queued;
    this.queued = null;
    if (next && !stopped) setTimeout(() => void this.send(next.text, next.files));
    else if (next) { this.ta.value = next.text; this.attached = next.files; this.drawAttached(); }
  }

  focus(): void { this.ta.focus(); }

  /** Show a conversation of the agent: its turns, with this pane's per-conversation state reset. */
  load(id: string | null, turns: Turn[], streaming = false): void {
    this.chatId = id;
    this.turns = turns; this.streaming = streaming; this.foldWork.clear(); this.openRows.clear(); this.thinkOpen.clear(); this.editing = -1;
    this.draw(); this.chrome();
  }

  /** Start over: Salty's conversation is not kept, so the agent drops it. */
  clear(): void {
    const id = this.chatId;
    this.stop();
    if (id) void api.agent.request("DELETE", `/a/v1/chats/${id}`).catch(() => undefined);
    this.load(null, []);
  }

  /** Attach a file of the chat's folder, as if it were dropped. */
  attachText(name: string, text: string): void {
    this.attached.push({ name, size: new TextEncoder().encode(text).length, text });
    this.drawAttached();
    this.ta.focus();
  }

  private sendState(): void {
    const model = loadedModel();
    // a message typed while the model loads waits for it, like one typed during a reply
    const can = !!model || !!this.opts.book || !!modelComing();
    this.sendBtn.disabled = !this.streaming && (!can || (!this.ta.value.trim() && !this.attached.length));
  }

  /** Redraw what depends on the machine: the placeholder, the composer's controls and the context used. */
  chrome(): void {
    const model = loadedModel();
    this.ta.placeholder = this.opts.placeholder();
    this.sendBtn.classList.toggle("stop", this.streaming);
    this.sendBtn.setAttribute("aria-label", this.streaming ? "Stop" : "Send");
    this.sendBtn.innerHTML = this.streaming ? ic("stop") : `${ic("up")}<span>Ask</span>`;
    this.sendState();
    if (model && this.queued && !this.streaming) {
      const next = this.queued;
      this.queued = null;
      void this.send(next.text, next.files);
      return;
    }
    this.queuedEl.hidden = !this.queued;
    if (this.queued) this.queuedEl.textContent = `${this.streaming ? "Sends when this reply ends" : "Sends when the model is ready"}: ${this.queued.text}`;
    if (this.opts.tools) {
      const cur = this.opts.mode?.() ?? "ask";
      this.left.innerHTML = `<button type="button" class="icon" data-clip aria-label="Attach" title="Attach">${ic("clip")}</button>`
        + `<div class="modew"><button type="button" class="proj" data-mode aria-haspopup="true" aria-expanded="${this.modeOpen}">${ic(MODES[cur].icon)}${esc(MODES[cur].name)}</button>`
        + `<div class="pop"${this.modeOpen ? "" : " hidden"}>${(Object.keys(MODES) as Mode[]).map((k) => `<button type="button" data-m="${k}"${k === cur ? ' aria-current="true"' : ""}>${ic(MODES[k].icon)}<span><b>${esc(MODES[k].name)}</b>${esc(MODES[k].says)}</span></button>`).join("")}</div></div>`
        + `<button type="button" class="icon" data-think aria-pressed="${this.think}" aria-label="Thinking" title="${this.think ? "Thinks before it answers" : "Answers without thinking"}">${ic("bulb")}</button>`;
    }
    const ctx = num(S.frame?.engine?.max_context) ? S.frame?.engine?.max_context : 0;
    const counted = usedTokens(this.turns);
    const used = counted || Math.ceil(this.turns.reduce((n, t) => n + (t.content || "").length + (t.reasoning || "").length, 0) / 4);
    this.note.textContent = ctx && this.turns.length ? `${counted ? "" : "~"}${used >= 1000 ? `${(used / 1000).toFixed(1)}K` : used} of ${ctx >= 1000 ? `${Math.round(ctx / 1000)}K` : ctx}` : "";
    this.note.title = ctx ? "Context this conversation uses" : "";
  }

  /** A message action: edit, resend, regenerate, branch or copy, on the message at turn index `i`. */
  private act(what: string, i: number): void {
    if (this.streaming && what !== "copy") return;
    if (what === "edit") { this.editing = i; this.draw(); const ta = this.thread.querySelector<HTMLTextAreaElement>(".me.ed textarea"); ta?.focus(); ta?.setSelectionRange(ta.value.length, ta.value.length); return; }
    if (what === "cancel") { this.editing = -1; this.draw(); return; }
    if (what === "resend") {
      const text = this.thread.querySelector<HTMLTextAreaElement>(".me.ed textarea")?.value.trim();
      const files = this.turns[i].files || [];
      if (!text && !files.length) return;
      this.editing = -1;
      void this.send(text ?? "", files, i);
      return;
    }
    if (what === "regen") {
      // the question this answer replied to is asked again; the answer and everything after it go
      let u = Math.min(i, this.turns.length - 1);
      while (u >= 0 && this.turns[u].role !== "user") u--;
      if (u < 0) return;
      const q = this.turns[u];
      void this.send(q.content, q.files || [], u);
      return;
    }
    if (what === "branch") { this.opts.branch?.(structuredClone(this.turns.slice(0, this.groupEnd(i)))); return; }
    if (what === "copy") {
      const end = this.groupEnd(i);
      const answer = this.turns.slice(i, end).filter((x) => x.role === "assistant").pop();
      void navigator.clipboard.writeText(this.turns[i].role === "user" ? this.turns[i].content : split(answer?.reasoning || "", answer?.content || "").body);
      shell.toast("Copied.", true);
    }
  }

  /** Apply or skip the first held action, if one waits; answers whether one did. */
  private decideKey(yes: boolean): boolean {
    const held = this.turns.find((t) => t.role === "tool" && t.pending && !t.decided);
    if (!held?.pending) return false;
    this.decide(held.pending.id, yes);
    return true;
  }

  /** The index after the message that starts at `i`: a question alone, or an answer with its tool rounds. */
  private groupEnd(i: number): number {
    if (this.turns[i]?.role === "user") return i + 1;
    let j = i;
    while (j < this.turns.length && this.turns[j].role !== "user" && !(j > i && this.turns[j].alone)) j++;
    return j;
  }

  /** Resolves once no reply streams (at once when none does). */
  idle(): Promise<void> {
    return this.streaming ? new Promise((r) => this.idlers.push(r)) : Promise.resolve();
  }

  stop(): void {
    if (!this.streaming || !this.chatId) return;
    void api.agent.request("POST", `/a/v1/chats/${this.chatId}/stop`).catch((e) => shell.toast((e as Error).message));
  }

  /** The user's decision on a held edit or command. */
  private decide(id: string, yes: boolean): void {
    if (!this.chatId) return;
    void api.agent.request("POST", `/a/v1/chats/${this.chatId}/decide`, { id, approve: yes }).catch((e) => shell.toast((e as Error).message));
  }

  /** Read pasted, dropped or picked files: text files by content, images as data URLs when the model reads images. */
  private async attach(files: File[]): Promise<void> {
    for (const f of files) {
      try {
        this.attached.push(await readAttachment(f, S.server.health?.images !== false));
      } catch (e) {
        shell.toast((e as Error).message);
      }
    }
    this.drawAttached();
    this.ta.focus();
  }

  private drawAttached(): void {
    this.att.innerHTML = this.attached.map((a, i) => `<span class="att">${a.image ? `<img src="${esc(a.image)}" alt="">` : ic("file")}<span>${esc(a.name)}</span><button type="button" data-unattach="${i}" aria-label="Remove ${esc(a.name)}">${ic("x")}</button></span>`).join("");
    this.sendState();
  }

  /** Ask a question: `from` is the turn an edited or regenerated question starts at (it and what follows go). */
  async send(text = this.ta.value.trim(), files: Attachment[] = this.attached, from?: number): Promise<void> {
    if (!text && !files.length) return;
    if (this.streaming || (!loadedModel() && !this.opts.book && modelComing())) {
      // typing never waits on the model: the question goes as soon as this reply ends, or the model is in
      this.queued = { text, files };
      this.ta.value = ""; this.resize();
      if (files === this.attached) { this.attached = []; this.drawAttached(); }
      this.chrome();
      return;
    }
    const model = loadedModel();
    if (!model && !this.opts.book) return;
    this.ta.value = ""; this.resize();
    if (files === this.attached) { this.attached = []; this.drawAttached(); }
    this.streaming = !!model;
    this.chrome(); this.draw(); this.opts.changed?.();
    try {
      const id = await this.opts.ensureChat();
      this.chatId = id;
      const ctx = S.frame?.engine?.max_context;
      await api.agent.request("POST", `/a/v1/chats/${id}/send`, {
        text, files, from, agent: this.opts.kind(), think: this.think, big: this.opts.speed?.() ?? false, model,
        mode: this.opts.mode?.() ?? "ask", max_context: num(ctx) ? ctx : 0, tz_min: new Date().getTimezoneOffset(),
      }, true);
    } catch (e) {
      this.streaming = false;
      shell.toast((e as Error).message);
      this.chrome(); this.draw(); this.opts.changed?.();
    }
  }

  /** Open one docs section from a book-mode list: its text arrives as Salty's next turn. */
  private async openDoc(path: string, heading: string): Promise<void> {
    if (!this.chatId) return;
    await api.agent.request("POST", `/a/v1/chats/${this.chatId}/doc`, { path, heading }, true).catch((e) => shell.toast((e as Error).message));
    // a section is read from its top
    requestAnimationFrame(() => {
      const last = this.thread.lastElementChild as HTMLElement | null;
      if (last) this.scroller.scrollTop = last.offsetTop - this.scroller.offsetTop - 12;
    });
  }

  private resize(): void {
    this.ta.style.height = "";
    if (this.ta.scrollHeight > this.ta.clientHeight) this.ta.style.height = `${Math.min(this.ta.scrollHeight, 200)}px`;
  }

  private schedule(): void {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => { this.frame = 0; this.draw(); this.chrome(); });
  }

  /** One tool call as a quiet step: an icon by kind (a spinner while it runs), the verb, the target and its outcome.
   * A done step opens to its diff, output or result; a running command streams its output below. */
  private stepRow(c: ToolCall, res: Turn | undefined): string {
    const r = rowFor(this.opts.kind(), c);
    const running = !res?.content;
    const failed = !!res?.content.startsWith("Error");
    const meta = running ? "" : failed ? "error" : res?.edit ? counts(res.edit.added, res.edit.removed)
      : esc([res?.note, res?.compacted ? "shortened" : ""].filter(Boolean).join(" · "));
    const detail = res?.edit?.diff ? `<div class="diff">${diffRows(res.edit.diff)}</div>`
      : c.function.name === "run" && res?.output != null ? `<div class="term">${esc(`$ ${res.command ?? r.arg}\n${res.output}`.trimEnd())}</div>`
        : res?.content ? `<div class="term">${esc(clip(res.content))}</div>` : "";
    const can = !running && !!detail;
    // a command shows its output while it runs
    const open = (running && c.function.name === "run" && !!res?.output) || (can && this.openRows.has(c.id));
    return `<div class="st"><button type="button" class="srow${open ? " open" : ""}" data-row="${esc(c.id)}"${can ? "" : " disabled"}>${running ? '<i class="spin"></i>' : ic(r.icon)}`
      + `<span>${esc(r.verb)}${r.arg ? ` <code>${esc(r.arg)}</code>` : ""}</span><em${failed ? ' class="bad"' : ""}>${meta}</em>${ic("chev", `chev${can ? "" : " ghost"}`)}</button>`
      + (open ? `<div class="sdet">${detail}</div>` : "") + `</div>`;
  }

  /** A held edit or command as a card: its diff or command line, then Skip and Apply while it waits, or what was decided. */
  private heldCard(res: Turn): string {
    const p = res.pending as NonNullable<Turn["pending"]>;
    const edit = p.kind === "edit";
    const head = edit ? `<b>Edit ${esc(p.path || "")}</b><span>${counts(p.added ?? 0, p.removed ?? 0)}</span>` : `<b>Run a command</b>`;
    const body = edit ? `<div class="diff">${diffRows(p.diff || "")}</div>`
      : `<div class="term">${esc(`$ ${p.command || ""}${res.output ? `\n${res.output}` : ""}`.trimEnd())}</div>`;
    const ask = !res.decided
      ? `<p>${edit ? "Apply this edit?" : "Run this command?"}</p><button type="button" class="btn" data-decide="${esc(p.id)}">Skip</button><button type="button" class="btn primary" data-decide="${esc(p.id)}" data-approve>${edit ? "Apply" : "Run"}</button>`
      : res.decided === "denied" ? `<p>Skipped</p>`
        : edit ? `<p class="done">Applied</p>` : res.content ? `<p class="done">Ran${res.note ? ` · ${esc(res.note)}` : ""}</p>` : `<p>Running</p>`;
    return `<div class="edit"><div class="head">${head}</div>${body}<div class="ask">${ask}</div></div>`;
  }

  /** The files an answer changed, with Review to open the Changes panel. */
  private changesCard(edits: NonNullable<Turn["edit"]>[]): string {
    const by = new Map<string, [number, number]>();
    for (const e of edits) { const c = by.get(e.path) ?? [0, 0]; by.set(e.path, [c[0] + e.added, c[1] + e.removed]); }
    let a = 0, d = 0;
    by.forEach(([x, y]) => { a += x; d += y; });
    const open = this.opts.uncommitted?.() ?? null;
    const still = !open || [...by.keys()].some((p) => open.has(p));
    return `<div class="edit"><div class="head"><b>${by.size} file${by.size === 1 ? "" : "s"} changed</b><span>${counts(a, d)}</span></div>`
      + `<div class="files">${[...by].map(([p, [x, y]]) => `<div><span>${esc(p)}</span><span>${counts(x, y)}</span></div>`).join("")}</div>`
      + `<div class="ask"><p>${still ? "Not committed yet" : "Committed"}</p><button type="button" class="btn" data-review>Review</button></div></div>`;
  }

  /** Put the messages' markup on screen, touching only the messages whose markup changed: a selection, an open
   * section and the scroll position in earlier messages stay as they are while the last one streams. */
  private reconcile(out: string[]): void {
    if (this.thread.children.length !== this.drawn.length || !this.thread.querySelector(":scope > .msg")) { this.thread.innerHTML = ""; this.drawn = []; }
    const tpl = document.createElement("template");
    out.forEach((h, k) => {
      if (this.drawn[k] === h) return;
      tpl.innerHTML = h;
      const node = tpl.content.firstElementChild as Element;
      const old = this.thread.children[k];
      if (old) old.replaceWith(node); else this.thread.appendChild(node);
      this.drawn[k] = h;
    });
    while (this.thread.children.length > out.length) this.thread.lastElementChild?.remove();
    this.drawn.length = out.length;
  }

  draw(): void {
    const stick = this.scroller.scrollHeight - this.scroller.scrollTop - this.scroller.clientHeight < 40;
    if (!this.turns.length) { this.thread.innerHTML = this.opts.empty(); this.drawn = []; return; }
    const out: string[] = [];
    let i = 0;
    while (i < this.turns.length) {
      if (this.turns[i].role === "user") { out.push(this.question(this.turns[i], i)); i++; continue; }
      const j = this.groupEnd(i);
      out.push(this.answer(i, j));
      i = j;
    }
    this.reconcile(out);
    // the caret sits at the end of the streamed text, inside its last block
    if (this.streaming) {
      const bb = this.thread.querySelector(".msg:last-child .ai.body");
      const lastBlock = bb?.firstElementChild && !bb.querySelector(".caret") ? deepestLast(bb) : null;
      if (lastBlock) lastBlock.insertAdjacentHTML("beforeend", '<span class="caret"></span>');
    }
    if (stick) this.scroller.scrollTop = this.scroller.scrollHeight;
  }

  private question(t: Turn, i: number): string {
    if (i === this.editing) {
      return `<div class="msg u"><div class="me ed"><textarea rows="3" spellcheck="false" aria-label="Edit the question">${esc(t.content)}</textarea>`
        + `<div class="row"><span></span><span><button type="button" class="btn bare" data-act="cancel" data-i="${i}">Cancel</button><button type="button" class="btn" data-act="resend" data-i="${i}">Send</button></span></div></div></div>`;
    }
    const files = (t.files || []).map((a) => a.image
      ? `<button type="button" class="shot" aria-label="Open ${esc(a.name)}"><img src="${esc(a.image)}" alt="${esc(a.name)}"></button>`
      : `<div class="fcard">${ic("file")}<div><b>${esc(a.name)}</b><span>${esc(kb(a.size))}${a.text ? ` · ${((a.text.match(/\n/g)?.length ?? 0) + 1).toLocaleString("en-US")} lines` : ""}</span></div></div>`).join("");
    return `<div class="msg u"><div class="me">${files}${t.content ? `<p>${esc(t.content)}</p>` : ""}</div>`
      + (this.streaming ? "" : `<div class="acts"><button type="button" data-act="edit" data-i="${i}" aria-label="Edit" title="Edit">${ic("edit")}</button><button type="button" data-act="copy" data-i="${i}" aria-label="Copy" title="Copy">${ic("copy")}</button></div>`) + `</div>`;
  }

  /** An answer: the text before its first step, its steps under "Working" (then "Worked for"), held actions as cards,
   * the answer itself with its meta line, and the files it changed. */
  private answer(i: number, j: number): string {
    const group = this.turns.slice(i, j);
    const answer = group.filter((x) => x.role === "assistant").pop() as Turn;
    if (answer.hits || (answer.query !== undefined && answer.error)) return `<div class="msg a"><div class="ai">${bookList(answer)}</div></div>`;
    const live = this.streaming && j === this.turns.length;
    const result = (c: ToolCall) => group.find((y) => y.role === "tool" && y.tool_call_id === c.id);
    let intro = "", steps = 0, held = "";
    const rows: string[] = [], edits: NonNullable<Turn["edit"]>[] = [];
    for (const x of group) {
      if (x.role !== "assistant" || !x.tool_calls?.length) continue;
      const said = split(x.reasoning || "", x.content || "").body;
      // what the model says before its first step leads the answer; what it says between steps sits among them
      if (said && !steps) intro = `<div class="ai">${render(said)}</div>`;
      else if (said) rows.push(`<div class="ai gsay">${render(said)}</div>`);
      for (const c of x.tool_calls) {
        const res = result(c);
        steps++;
        if (res?.edit) edits.push(res.edit);
        if (res?.pending) held += this.heldCard(res);
        else rows.push(this.stepRow(c, res));
      }
    }
    const waiting = group.some((x) => x.pending && !x.decided);
    const last = answer.tool_calls?.length ? null : answer;
    const sp = last ? split(last.reasoning || "", last.content || "") : { think: "", body: "" };
    let h = intro;
    if (rows.length) {
      const took = group.find((x) => num(x.took))?.took;
      const head = live || waiting ? "Working" : `Worked${took ? ` for ${Math.max(1, Math.round(took))} s` : ""} · ${steps} step${steps === 1 ? "" : "s"}`;
      const open = !this.foldWork.has(i);
      h += `<div class="steps${open ? " open" : ""}"><button type="button" class="ghead" data-fold="${i}" aria-expanded="${open}">${ic("chev")}<span>${esc(head)}</span></button><div class="glist">${rows.join("")}</div></div>`;
    }
    h += held;
    const thinking = live && !sp.body;
    const thinkOpen = this.thinkOpen.has(i);
    const tail = thinking ? sp.think.trim().split("\n").pop()?.slice(-140) ?? "" : "";
    const think = sp.think ? `<div class="think${thinkOpen ? " open" : ""}"><button type="button" data-thought="${i}">${ic("chev")}${thinking ? "Thinking" : "Thought"}${tail && !thinkOpen ? `<i>${esc(tail)}</i>` : ""}</button><div>${esc(sp.think)}</div></div>` : "";
    if (answer.speed) h += speedHead(answer.speed);
    const writing = live && !waiting && !!last;
    if (sp.body || writing || answer.error || answer.stopped || (!live && answer.stats)) {
      const q = this.turns.slice(0, i).reverse().find((x) => x.role === "user");
      const images = q?.files?.filter((f) => f.image).length ?? 0, files = (q?.files?.length ?? 0) - images;
      const extra = [steps ? `${steps} tool call${steps === 1 ? "" : "s"}` : "", images ? `${images} image${images === 1 ? "" : "s"}` : "", files ? `${files} file${files === 1 ? "" : "s"}` : "", answer.stopped ? "stopped" : ""];
      const meta = live ? "" : metaLine(answer.stats || "", extra.filter(Boolean));
      const retry = answer.error || answer.stopped ? "Retry" : "Regenerate";
      const acts = !live && !this.streaming && !this.opts.book
        ? `<div class="acts${answer.error || answer.stopped ? " show" : ""}"><button type="button" data-act="copy" data-i="${i}" aria-label="Copy" title="Copy">${ic("copy")}</button>`
          + `<button type="button" data-act="regen" data-i="${i}" aria-label="${retry}" title="${retry}">${ic("redo")}</button>`
          + `${this.opts.branch ? `<button type="button" data-act="branch" data-i="${i}" aria-label="Branch from here" title="Branch from here">${ic("fork")}</button>` : ""}</div>`
        : "";
      h += `<div class="ai body">${think}${sp.body ? render(sp.body) : writing && !think ? "<p></p>" : ""}`
        + `${answer.error ? `<div class="err">${esc(answer.error)}</div>` : ""}${meta ? `<div class="meta">${meta}</div>` : ""}${acts}</div>`;
    } else if (think) h += `<div class="ai body">${think}</div>`;
    if (edits.length && !live) h += this.changesCard(edits);
    return `<div class="msg a">${h}</div>`;
  }
}

/** The answer's meta line: its speed and time to the first token, then what went with it, such as "3 tool calls". */
export function metaLine(stats: string, extra: string[]): string {
  const parts = stats.split(" · ").filter((p) => p && !/ tokens$/.test(p)).map((p) => (/tok\/s$/.test(p) ? `<b>${esc(p)}</b>` : esc(p)));
  return [...parts, ...extra.map(esc)].join(" · ");
}

function clip(text: string): string {
  const lines = text.split("\n");
  return lines.slice(0, 60).join("\n") + (lines.length > 60 ? `\n... ${lines.length - 60} more lines` : "");
}

function bookList(t: Turn): string {
  const hits = t.hits || [];
  const best = bestHeading(t.query || "", hits);
  let h = `<div class="book"><p>No model is loaded, so Salty is reading Basalt's docs instead of answering.`;
  if (best) h += ` The closest section is <b>${esc(best.heading)}</b> in ${esc(best.path)}.`;
  else if (hits.length) h += " These sections mention it:";
  else if (!t.error) h += " The docs have nothing on that; try other words.";
  h += `</p>`;
  for (const x of hits) {
    h += `<div class="hit"><div><b>${esc(x.path)} · ${esc(x.heading)}</b><span>${esc(plainLine(x.snippet))}</span></div><button type="button" class="btn" data-doc="${esc(x.path)}" data-heading="${esc(x.heading)}">Open</button></div>`;
  }
  if (t.error) h += `<div class="err">${esc(t.error)}</div>`;
  return `${h}</div>`;
}

/** Where the caret goes in the streamed text: the last block's deepest last inline element. */
function deepestLast(el: Element): Element {
  let e = el;
  while (e.lastElementChild && !["PRE", "TABLE", "DIV", "BUTTON"].includes(e.lastElementChild.tagName) && !e.lastElementChild.classList.contains("think")) e = e.lastElementChild;
  return e.tagName === "DIV" && e !== el ? (e.querySelector("code") || e) : e;
}

const TEXT_MAX = 256 * 1024, IMAGE_MAX = 10 * 1024 * 1024;

export function kb(n: number): string {
  return n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${Math.round(n / 1024)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** A pasted, dropped or picked file as an attachment: an image as a data URL, else text when it is text (no NUL bytes). */
export async function readAttachment(f: File, images: boolean): Promise<Attachment> {
  const name = f.name || (f.type.startsWith("image/") ? "pasted image" : "pasted file");
  if (f.type.startsWith("image/")) {
    if (!images) throw new Error(`${name}: the loaded model does not read images`);
    if (f.size > IMAGE_MAX) throw new Error(`${name} is ${kb(f.size)}: images up to ${kb(IMAGE_MAX)} go with a question`);
    const bytes = new Uint8Array(await f.arrayBuffer());
    let bin = "";
    for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return { name, size: f.size, image: `data:${f.type};base64,${btoa(bin)}` };
  }
  if (f.size > TEXT_MAX) throw new Error(`${name} is ${kb(f.size)}: text files up to ${kb(TEXT_MAX)} go with a question`);
  const text = await f.text();
  if (text.includes("\u0000")) throw new Error(`${name} is not a text file or an image`);
  return { name, size: f.size, text };
}

/** The first reply's speed, large and calm: live while it streams, the final figures once it ends. */
export function speedHead(sp: NonNullable<Turn["speed"]>): string {
  const tps = sp.tps ? Math.round(sp.tps) : 0;
  return `<div class="stats speed"><div class="stat"><span>Writing</span><b>${tps || "..."}<small>tok/s</small></b><em>${sp.done ? "this reply" : "so far"}</em></div>`
    + `<div class="stat"><span>First token</span><b>${sp.ttft.toFixed(2)}<small>s</small></b><em>after the question</em></div>`
    + `<div class="stat"><span>Written</span><b>${sp.n}<small>tokens</small></b><em>${sp.done ? "in all" : "so far"}</em></div></div>`;
}
