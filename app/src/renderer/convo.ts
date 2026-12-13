// One conversation pane: the messages and the composer. The conversation itself lives in the agent (a Rust binary),
// which streams the model's reply, runs the tools and keeps the chat; this pane sends questions, approvals and stops,
// and draws the patches of turns the agent sends back. The Chat page and the Salty drawer each hold one.
import type { AgentEvent, ToolCall } from "../shared/api";
import { diffLines, esc, ICON, num } from "./dom";
import { render, split } from "./markdown";
import { modeFor, rowFor, type AgentKind } from "./rows";
import { usedTokens, type Attachment, type Turn } from "./turns";
import { bestHeading, plainLine } from "./salty";
import { api, loadedModel, modelComing, S } from "./store";
import { modelEntry } from "./entry";
import { shell } from "./views/view";

export interface ConvoOptions {
  /** The agent the next question goes to. */
  kind: () => AgentKind;
  /** The send button's word when it is not "Send". */
  sendLabel?: string;
  /** The chat's folder, for the approval rules shown under the composer. */
  folderId?: () => string | undefined;
  /** The conversation's id in the agent, made on the first question. */
  ensureChat: () => Promise<string>;
  /** A command was approved "always": the folder's rules now hold it. */
  always?: (command: string) => void;
  /** Without a loaded model, answer from the docs (Salty's book mode). */
  book?: boolean;
  placeholder: () => string;
  /** Markup shown while the conversation is empty. */
  empty: () => string;
  /** Called when a turn starts or ends, so the owner can redraw its header. */
  changed?: () => void;
  /** Start a new conversation from these turns (Branch from here); without it the action is not offered. */
  branch?: (turns: Turn[]) => void;
  /** The model wrote the chat's title. */
  titled?: (title: string) => void;
  /** Whether the next reply shows its speed large (the first reply ever); `spoke` is told once it has. */
  speed?: () => boolean;
  spoke?: () => void;
}

export class Convo {
  turns: Turn[] = [];
  streaming = false;
  think = true;
  /** The conversation in the agent that this pane shows. */
  chatId: string | null = null;
  private openWork = new Set<number>();
  // tool rows opened to show their result, by call id
  private openRows = new Set<string>();
  private readonly msgs: HTMLElement;
  private readonly ta: HTMLTextAreaElement;
  private readonly sendBtn: HTMLButtonElement;
  private readonly tgl: HTMLElement;
  private readonly att: HTMLElement;
  // files pasted or dropped into the composer, sent with the next question
  private attached: Attachment[] = [];
  private frame = 0;
  // the markup each message was last drawn with, so a redraw replaces only the messages that changed
  private drawn: string[] = [];
  // Thinking sections the user opened or closed by hand, by message index
  private thinkOpen = new Map<number, boolean>();
  // the user message being edited in place, by turn index
  private editing = -1;
  private idlers: (() => void)[] = [];
  // a question typed while a reply streams, sent when it ends
  private queued: { text: string; files: Attachment[] } | null = null;

  constructor(readonly root: HTMLElement, private readonly opts: ConvoOptions) {
    root.innerHTML = `<div class="msgs"></div><div class="att" hidden></div><div class="cin"><textarea rows="1"></textarea><button type="button" class="btn">${esc(this.opts.sendLabel ?? "Send")}</button></div><div class="tgl"></div>`;
    this.att = root.querySelector(".att") as HTMLElement;
    this.msgs = root.querySelector(".msgs") as HTMLElement;
    this.ta = root.querySelector("textarea") as HTMLTextAreaElement;
    this.sendBtn = root.querySelector(".cin .btn") as HTMLButtonElement;
    this.tgl = root.querySelector(".tgl") as HTMLElement;
    this.ta.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        // with the composer empty, Enter answers a held action
        if (!this.ta.value.trim() && this.decideKey(true)) return;
        void this.send();
      } else if (e.key === "Escape") {
        // Escape denies a held action first; otherwise it stops the reply
        if (this.decideKey(false)) e.preventDefault();
        else if (this.streaming) { e.preventDefault(); this.stop(); }
      }
    });
    this.msgs.addEventListener("keydown", (e) => {
      const ta = (e.target as HTMLElement).closest(".cm.u.ed textarea");
      if (!ta) return;
      const i = this.editing;
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); this.act("resend", i); }
      else if (e.key === "Escape") { e.preventDefault(); this.act("cancel", i); }
    });
    root.addEventListener("keydown", (e) => {
      // Enter approves and Escape denies a held action wherever the focus is in this pane, except in a text field
      if ((e.target as HTMLElement).closest("textarea, input")) return;
      if (e.key === "Enter" && this.decideKey(true)) e.preventDefault();
      else if (e.key === "Escape" && this.decideKey(false)) e.preventDefault();
    });
    this.ta.addEventListener("input", () => this.resize());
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
    this.att.addEventListener("click", (e) => {
      const x = (e.target as HTMLElement).closest<HTMLElement>("[data-unattach]");
      if (x) { this.attached.splice(Number(x.dataset.unattach), 1); this.drawAttached(); }
    });
    this.sendBtn.addEventListener("click", () => (this.streaming ? this.stop() : void this.send()));
    this.tgl.addEventListener("click", (e) => {
      if ((e.target as HTMLElement).closest("[data-think]")) { this.think = !this.think; this.chrome(); }
    });
    this.msgs.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      const copy = t.closest<HTMLElement>("[data-copy]");
      if (copy) {
        const pre = copy.closest(".cc")?.querySelector("pre");
        void navigator.clipboard.writeText(pre?.dataset.raw ?? pre?.textContent ?? "");
        copy.classList.add("done"); setTimeout(() => copy.classList.remove("done"), 1200);
        return;
      }
      if (t.closest("[data-entry]")) { const entry = modelEntry(t.closest(".cc")?.querySelector("pre")?.textContent || ""); if (entry) shell.go("settings", { entry }); return; }
      const w = t.closest<HTMLElement>("[data-work]");
      if (w) { const i = Number(w.dataset.work); if (this.openWork.has(i)) this.openWork.delete(i); else this.openWork.add(i); this.draw(); return; }
      const row = t.closest<HTMLElement>("[data-row]");
      if (row && !t.closest("button, .appr")) { const id = row.dataset.row as string; if (this.openRows.has(id)) this.openRows.delete(id); else this.openRows.add(id); this.draw(); return; }
      const doc = t.closest<HTMLElement>("[data-doc]");
      if (doc) { void this.openDoc(doc.dataset.doc as string, doc.dataset.heading as string); return; }
      const act = t.closest<HTMLElement>("[data-act]");
      if (act) { this.act(act.dataset.act as string, Number(act.dataset.i)); return; }
      const dec = t.closest<HTMLElement>("[data-decide]");
      if (dec) { this.decide(dec.dataset.decide as string, dec.dataset.approve !== undefined, dec.dataset.always !== undefined); return; }
      const ext = t.closest<HTMLAnchorElement>("a[data-ext]");
      if (ext) e.preventDefault();
    });
    // a Thinking section stays as the user left it; only a click on its summary changes that
    this.msgs.addEventListener("click", (e) => {
      const d = (e.target as HTMLElement).closest("summary")?.parentElement;
      if (d instanceof HTMLDetailsElement && d.classList.contains("think")) this.thinkOpen.set(Number(d.dataset.i), !d.open);
    }, true);
    api.agent.onEvent((ev) => this.onEvent(ev));
    this.chrome();
    this.draw();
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
    this.turns = turns; this.streaming = streaming; this.openWork.clear(); this.openRows.clear(); this.thinkOpen.clear(); this.editing = -1;
    this.draw(); this.chrome();
  }

  /** Start over: Salty's conversation is not kept, so the agent drops it. */
  clear(): void {
    const id = this.chatId;
    this.stop();
    if (id) void api.agent.request("DELETE", `/a/v1/chats/${id}`).catch(() => undefined);
    this.load(null, []);
  }

  /** Redraw what depends on the machine: the placeholder, the send button and the empty state. */
  chrome(): void {
    const model = loadedModel();
    this.ta.placeholder = this.opts.placeholder();
    this.sendBtn.textContent = this.streaming ? "Stop" : this.opts.sendLabel ?? "Send";
    // a message typed while the model loads waits for it, like one typed during a reply
    const coming = !model && !this.opts.book && !!modelComing();
    this.sendBtn.disabled = !this.streaming && !model && !this.opts.book && !coming;
    if (model && this.queued && !this.streaming) {
      const next = this.queued;
      this.queued = null;
      void this.send(next.text, next.files);
      return;
    }
    const ctx = num(S.frame?.engine?.max_context) ? S.frame?.engine?.max_context : 0;
    const counted = usedTokens(this.turns);
    const used = counted || Math.ceil(this.turns.reduce((n, t) => n + (t.content || "").length + (t.reasoning || "").length, 0) / 4);
    // book mode searches the docs; no model thinks, so there is nothing to toggle
    const bookOnly = this.opts.book && !model;
    this.tgl.innerHTML = (bookOnly ? "" : `<button type="button" data-think class="${this.think ? "on" : ""}">Thinking</button>`)
      + (this.queued ? `<span class="acc">${this.streaming ? "Sends when this reply ends" : "Sends when the model is ready"}: ${esc(this.queued.text.slice(0, 40))}${this.queued.text.length > 40 ? "..." : ""}</span>` : "")
      + (bookOnly ? `<span>Answers come from Basalt's docs</span>` : this.opts.book ? `<span>Reads Basalt's docs and this machine's state</span>` : `${modeFor(this.opts.kind(), this.opts.folderId?.()) ? `<span>${esc(modeFor(this.opts.kind(), this.opts.folderId?.()))}</span>` : ""}<span>Sampling: the model's own</span>`)
      + (ctx ? `<span class="r">${counted ? "" : "~"}${used >= 1000 ? `${(used / 1000).toFixed(1)}K` : used} / ${ctx >= 1000 ? `${Math.round(ctx / 1000)}K` : ctx}</span>` : "");
  }

  /** A message action: edit, resend, regenerate, branch or copy, on the message at turn index `i`. */
  private act(what: string, i: number): void {
    if (this.streaming && what !== "copy") return;
    if (what === "edit") { this.editing = i; this.draw(); const ta = this.msgs.querySelector<HTMLTextAreaElement>(".cm.u.ed textarea"); ta?.focus(); ta?.setSelectionRange(ta.value.length, ta.value.length); return; }
    if (what === "cancel") { this.editing = -1; this.draw(); return; }
    if (what === "resend") {
      const text = this.msgs.querySelector<HTMLTextAreaElement>(".cm.u.ed textarea")?.value.trim();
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
      shell.toast("Copied.");
    }
  }

  /** Approve or deny the first held action, if one waits; answers whether one did. */
  private decideKey(yes: boolean): boolean {
    const held = this.turns.find((t) => t.role === "tool" && t.pending && !t.decided);
    if (!held?.pending) return false;
    this.decide(held.pending.id, yes, false);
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

  /** The user's decision on a held action; for a command, whether to allow it from now on. */
  private decide(id: string, yes: boolean, always: boolean): void {
    if (!this.chatId) return;
    const command = this.turns.find((t) => t.pending?.id === id)?.pending?.command ?? "";
    void api.agent.request("POST", `/a/v1/chats/${this.chatId}/decide`, { id, approve: yes, always })
      .then(() => { if (always && yes) this.opts.always?.(command); })
      .catch((e) => shell.toast((e as Error).message));
  }

  /** Read pasted or dropped files: text files by content, images as data URLs when the model reads images. */
  private async attach(files: File[]): Promise<void> {
    for (const f of files) {
      try {
        const a = await readAttachment(f, S.server.health?.images !== false);
        this.attached.push(a);
      } catch (e) {
        shell.toast((e as Error).message);
      }
    }
    this.drawAttached();
    this.ta.focus();
  }

  private drawAttached(): void {
    this.att.hidden = !this.attached.length;
    this.att.innerHTML = this.attached.map((a, i) => `<span class="af">${a.image ? `<img src="${esc(a.image)}" alt="">` : ICON.doc}<span>${esc(a.name)}</span><em>${esc(kb(a.size))}</em><button type="button" data-unattach="${i}" title="Remove">${ICON.close}</button></span>`).join("");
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
        max_context: num(ctx) ? ctx : 0, tz_min: new Date().getTimezoneOffset(),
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
      const last = this.msgs.lastElementChild as HTMLElement | null;
      if (last) this.msgs.scrollTop = last.offsetTop - this.msgs.offsetTop - 12;
    });
  }

  private resize(): void {
    this.ta.style.height = "auto";
    this.ta.style.height = `${Math.min(this.ta.scrollHeight, 200)}px`;
  }

  private schedule(): void {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => { this.frame = 0; this.draw(); this.chrome(); });
  }

  /** One tool call as a row; a held edit or command adds its diff or command line and the approve and deny buttons. */
  private toolRow(c: ToolCall, res: Turn | undefined): string {
    const r = rowFor(this.opts.kind(), c);
    const state = !res || (!res.content && !res.pending) ? "running" : res.pending ? "waiting for you" : res.content.startsWith("Error") ? "error" : res.decided === "denied" ? "denied" : [res.note, res.compacted ? "shortened" : ""].filter(Boolean).join(" · ");
    const done = !!res?.content && !res.pending;
    let h = `<div class="tch${done ? " can" : ""}"${done ? ` data-row="${esc(c.id)}"` : ""}><span class="ti">${r.icon}</span><span>${esc(r.verb)}</span><span class="ta">${esc(r.arg)}</span><span class="to${state === "running" || state === "waiting for you" ? " run" : ""}">${esc(state)}</span></div>`;
    if (done && this.openRows.has(c.id)) {
      const lines = (res?.content || "").split("\n");
      const shown = lines.slice(0, 60).join("\n") + (lines.length > 60 ? `\n... ${lines.length - 60} more lines` : "");
      h += `<pre class="tres">${esc(shown)}</pre>`;
    }
    const p = res?.pending;
    if (p) {
      const what = p.kind === "edit"
        ? `<div class="cc"><div class="cch"><span>${esc(p.path || "")} · +${p.added ?? 0} −${p.removed ?? 0}</span></div><pre>${diffLines(p.diff || "")}</pre></div>`
        : `<div class="cc"><div class="cch"><span>run in the folder</span></div><pre>$ ${esc(p.command || "")}</pre></div>`;
      h += `<div class="appr">${what}<div class="act"><button type="button" class="btn" data-decide="${esc(p.id)}" data-approve>${p.kind === "edit" ? "Apply the edit" : "Run it"}</button>${p.kind === "run" ? `<button type="button" class="btn q" data-decide="${esc(p.id)}" data-approve data-always>Always allow this command</button>` : ""}<button type="button" class="btn q" data-decide="${esc(p.id)}">Deny</button></div></div>`;
    }
    return h;
  }

  /** Put the messages' markup on screen, touching only the messages whose markup changed: a selection, an open
   * section and the scroll position in earlier messages stay as they are while the last one streams. */
  private reconcile(out: string[]): void {
    if (this.msgs.children.length !== this.drawn.length || !this.msgs.querySelector(":scope > .cm")) { this.msgs.innerHTML = ""; this.drawn = []; }
    const tpl = document.createElement("template");
    out.forEach((h, k) => {
      if (this.drawn[k] === h) return;
      tpl.innerHTML = h;
      const node = tpl.content.firstElementChild as Element;
      const old = this.msgs.children[k];
      if (old) old.replaceWith(node); else this.msgs.appendChild(node);
      this.drawn[k] = h;
    });
    while (this.msgs.children.length > out.length) this.msgs.lastElementChild?.remove();
    this.drawn.length = out.length;
  }

  draw(): void {
    const stick = this.msgs.scrollHeight - this.msgs.scrollTop - this.msgs.clientHeight < 40;
    if (!this.turns.length) { this.msgs.innerHTML = this.opts.empty(); this.drawn = []; return; }
    const out: string[] = [];
    // an answer's tool rounds fold into one "Worked" row above the text, as in the console
    let i = 0;
    while (i < this.turns.length) {
      const t = this.turns[i];
      if (t.role === "user") {
        out.push(i === this.editing
          ? `<div class="cm u ed"><textarea rows="3" spellcheck="false">${esc(t.content)}</textarea><div class="acts"><button type="button" class="btn" data-act="resend" data-i="${i}">Send</button><button type="button" class="btn q" data-act="cancel" data-i="${i}">Cancel</button></div></div>`
          : `<div class="cm u">${t.files?.length ? `<div class="afs">${t.files.map((a) => a.image ? `<img class="ai" src="${esc(a.image)}" alt="${esc(a.name)}">` : `<span class="af">${ICON.doc}<span>${esc(a.name)}</span><em>${esc(kb(a.size))}</em></span>`).join("")}</div>` : ""}${t.content ? `<div class="bb">${esc(t.content)}</div>` : ""}${this.streaming ? "" : `<div class="acts"><button type="button" data-act="edit" data-i="${i}">Edit</button><button type="button" data-act="copy" data-i="${i}">Copy</button></div>`}</div>`);
        i++; continue;
      }
      let j = i;
      const work: string[] = [];
      while (j < this.turns.length && this.turns[j].role !== "user" && !(j > i && this.turns[j].alone)) {
        const x = this.turns[j];
        for (const c of x.tool_calls || []) work.push(this.toolRow(c, this.turns.find((y) => y.role === "tool" && y.tool_call_id === c.id)));
        j++;
      }
      const answer = this.turns.slice(i, j).filter((x) => x.role === "assistant").pop() as Turn;
      if (answer.hits || (answer.query !== undefined && answer.error)) { out.push(`<div class="cm a" style="max-width:100%;width:100%">${bookList(answer)}</div>`); i = j; continue; }
      const live = this.streaming && j === this.turns.length;
      const sp = split(answer.reasoning || "", answer.content || "");
      let h = "";
      const waiting = this.turns.slice(i, j).some((x) => x.pending && !x.decided);
      // the thought sits inside what it belongs to: the reply's bubble, or the Worked block of a turn without text
      const thinkOpen = this.thinkOpen.get(i) ?? false;
      const thinking = live && !sp.body;
      const tail = thinking ? sp.think.trim().split("\n").pop()?.slice(-140) ?? "" : "";
      const think = sp.think ? `<details class="think" data-i="${i}"${thinkOpen ? " open" : ""}><summary>${thinking ? "Thinking" : "Thought"}${tail && !thinkOpen ? `<span class="tail">${esc(tail)}</span>` : ""}</summary><div>${esc(sp.think)}</div></details>` : "";
      const bubble = !!sp.body || (live && !waiting);
      if (work.length) {
        // open while it works or waits on the user; afterwards one line, until clicked
        const open = this.openWork.has(i) !== (live || waiting);
        h += `<div class="worked" data-work="${i}"><span class="ti">${ICON.pulse}</span>Worked <em>${work.length} step${work.length === 1 ? "" : "s"}</em><span style="margin-left:auto">${open ? ICON.up : ICON.down}</span></div>`;
        if (open) h += `<div class="tth">${work.join("")}${bubble ? "" : think}</div>`;
      } else if (!bubble) h += think;
      const caret = live ? '<span class="caret"></span>' : "";
      if (answer.speed) h += speedHead(answer.speed, loadedModel(), S.machine?.name);
      // while an action waits for the user, nothing is being written: no empty bubble with a caret
      if (bubble) h += `<div class="bb">${think}${sp.body ? render(sp.body) : ""}${caret && !sp.body ? caret : ""}</div>`;
      if (answer.error) h += `<div class="err-line">${esc(answer.error)}</div>`;
      if (answer.stopped) h += `<div class="st">stopped</div>`;
      const stats = [this.opts.kind() !== "none" && work.length ? `${work.length} tool call${work.length === 1 ? "" : "s"}` : "", answer.stats || ""].filter(Boolean).join(" · ");
      if (stats && !live) h += `<div class="st">${esc(stats)}</div>`;
      if (!live && !this.streaming && !this.opts.book) {
        h += `<div class="acts${answer.error || answer.stopped ? " show" : ""}"><button type="button" data-act="copy" data-i="${i}">Copy</button><button type="button" data-act="regen" data-i="${i}">${answer.error || answer.stopped ? "Retry" : "Regenerate"}</button>`
          + `${this.opts.branch ? `<button type="button" data-act="branch" data-i="${i}">Branch from here</button>` : ""}</div>`;
      }
      out.push(`<div class="cm a">${h}</div>`);
      i = j;
    }
    this.reconcile(out);
    // the caret sits at the end of the streamed text, inside its last block
    if (this.streaming) {
      const bb = this.msgs.querySelector(".cm:last-child .bb");
      const lastBlock = bb?.lastElementChild && !bb.lastElementChild.classList.contains("caret") ? deepestLast(bb.lastElementChild) : null;
      if (lastBlock && !bb?.querySelector(".caret")) lastBlock.insertAdjacentHTML("beforeend", '<span class="caret"></span>');
    }
    if (stick) this.msgs.scrollTop = this.msgs.scrollHeight;
  }
}

function bookList(t: Turn): string {
  const hits = t.hits || [];
  const best = bestHeading(t.query || "", hits);
  let h = `<div class="book"><div class="lead">No model is loaded, so Salty is reading Basalt's docs instead of answering.`;
  if (best) h += ` The closest section is <b>${esc(best.heading)}</b> in ${esc(best.path)}.`;
  else if (hits.length) h += " These sections mention it:";
  else if (!t.error) h += " The docs have nothing on that; try other words.";
  h += `</div>`;
  for (const x of hits) {
    h += `<div class="hit"><div><b>${esc(x.path)} · ${esc(x.heading)}</b><span>${esc(plainLine(x.snippet))}</span></div><button type="button" class="btn q" data-doc="${esc(x.path)}" data-heading="${esc(x.heading)}">Open</button></div>`;
  }
  if (t.error) h += `<div class="err-line">${esc(t.error)}</div>`;
  return `${h}</div>`;
}

function deepestLast(el: Element): Element {
  let e = el;
  while (e.lastElementChild && !["PRE", "TABLE", "DIV"].includes(e.lastElementChild.tagName)) e = e.lastElementChild;
  return e.tagName === "DIV" ? (e.querySelector("code") || e) : e;
}

const TEXT_MAX = 256 * 1024, IMAGE_MAX = 10 * 1024 * 1024;

function kb(n: number): string {
  return n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${Math.round(n / 1024)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** A pasted or dropped file as an attachment: an image as a data URL, else text when it is text (no NUL bytes). */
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
export function speedHead(sp: NonNullable<Turn["speed"]>, model: string | null, machine?: string): string {
  const tps = sp.tps ? Math.round(sp.tps) : 0;
  return `<div class="speed"><div><div class="v">${tps || "..."}<small>tok/s</small></div><div class="l">${esc(`${model || "The model"}${machine ? ` on ${machine}` : ""}, ${sp.done ? "this reply" : "so far"}`)}</div></div>`
    + `<div><div class="v2">${sp.ttft.toFixed(2)}<small>s</small></div><div class="l">to the first token</div></div>`
    + `<div><div class="v2">${sp.n}<small>tokens</small></div><div class="l">${sp.done ? "written" : "so far"}</div></div></div>`;
}
