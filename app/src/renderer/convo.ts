// One conversation pane: the messages and the composer. The conversation itself lives in the agent (a Rust binary),
// which streams the model's reply, runs the tools and keeps the chat; this pane sends questions, decisions and stops,
// and draws the patches of turns the agent sends back. The chat and Salty's panel each hold one.
import type { AgentEvent, ToolCall } from "../shared/api";
import { chatLevel, fit, levels, rememberLevel, takesImages, think } from "./thinking";
import { counts, diffRows, errText, esc, hexLoad, ic, lightbox, num } from "./dom";
import { render, split } from "./markdown";
import { rowFor, type AgentKind, type Mode } from "./rows";
import { HTML, IMAGE } from "./views/project";

/** The tools whose results are prose (docs, a subagent's answer), shown as markdown rather than as output. */
const PROSE = new Set(["read_doc", "search_docs", "task"]);
import { agentCompactAt, ring } from "./ctxring";
import { heldOf, usedTokens, type Attachment, type Turn } from "./turns";
import { foldLabel, groupItems, grouped, itemsOf, nowItem, runLabel, runOpen, stepCount, thoughtLabel, type Grouped, type Item } from "./grouping";
import { api, loadedModel, modelComing, S } from "./store";
import { pickMany } from "./picker";
import { PopMenu, type PMEntry } from "./popmenu";
import { plusEntries, type ServerModel } from "./plusmenu";
import { openAgentSettings } from "./agentsettings";
import { modelEntry } from "./entry";
import { shell } from "./views/view";
import { appliedFiles, mayOpenFiles } from "./autoopen";

export interface ConvoOptions {
  /** The agent the next question goes to. */
  kind: () => AgentKind;
  /** The chat folder's name, for the steps that act on the folder itself. */
  folder?: () => string;
  /** Show a file of the chat's folder in the Files panel (a step that wrote an image opens it there). */
  openFile?: (path: string) => void;
  /** The composer's + menu, mode picker and thinking switch (the chat has them; Salty does not). */
  tools?: boolean;
  /** How edits and commands go in this chat, and a change to it from the picker. */
  mode?: () => Mode;
  setMode?: (m: Mode) => void;
  /** The conversation's id in the agent, made on the first question. */
  ensureChat: () => Promise<string>;
  /** Answers from its own model on this computer (Salty), so a question never waits for the server's model. */
  own?: boolean;
  /** The composer's placeholder; `model` is the model the next question goes to ("" while none is loaded). */
  placeholder: (model: string) => string;
  /** Markup shown while the conversation is empty. */
  empty: () => string;
  /** Why nothing can be sent yet (the composer is off with it as its placeholder), or null. */
  blocked?: () => string | null;
  /** Markup docked above the composer while there are turns (a choice to make before the next message), or "". */
  gate?: () => string;
  /** Called when a turn starts or ends, so the owner can redraw what depends on it. */
  changed?: () => void;
  /** Start a new conversation from these turns (Branch from here); without it the action is not offered. */
  branch?: (turns: Turn[]) => void;
  /** The model wrote the chat's title. */
  titled?: (title: string) => void;
}

const MODES: Record<Mode, { icon: "hand" | "bolt"; name: string; says: string }> = {
  ask: { icon: "hand", name: "Ask for edits", says: "Edits and commands wait for your OK" },
  auto: { icon: "bolt", name: "Auto", says: "Edits and commands run, and git keeps every change" },
};

export class Convo {
  turns: Turn[] = [];
  streaming = false;
  /** The thinking level picked for this chat, by id (see thinking.ts). */
  level = chatLevel(null);
  private thinkOpenMenu = false;
  /** Tool calls whose written file was already shown in Files, so a patch that repeats a step does not open it again. */
  private opened = new Set<string>();
  /** The conversation in the agent that this pane shows. */
  chatId: string | null = null;
  /** Answers whose fold the reader opened, by the index of their first turn. */
  private foldWork = new Set<number>();
  /** Runs of steps in an opened fold that the reader opened or closed, by the run's first item. */
  private openRuns = new Map<string, boolean>();
  /** When each thought started and ended on screen, for "Thought for N s", by the index of its turn. */
  private thinkClock = new Map<number, { from: number; to?: number }>();
  /** The streaming answer: what is on screen of it, so each frame only appends (see fillLive). */
  private live: { el: Element | null; settled: string; tail: string; think: string } = { el: null, settled: "", tail: "", think: "" };
  private liveText = { body: "", think: "" };
  // steps opened to show their diff or output, by call id
  private openRows = new Set<string>();
  // thoughts the user opened, by the index of their turn
  private thinkOpen = new Set<number>();
  private readonly scroller: HTMLElement;
  private readonly thread: HTMLElement;
  private readonly ta: HTMLTextAreaElement;
  private readonly sendBtn: HTMLButtonElement;
  private readonly left: HTMLElement;
  private readonly note: HTMLElement;
  private readonly queuedEl: HTMLElement;
  private readonly att: HTMLElement;
  /** Held edits and commands, as cards docked above the composer (the first one is answered). */
  private readonly dock: HTMLElement;
  private dockKey = "";
  /** Cards whose Deny asks for a reason, and cards answered but not yet withdrawn by the agent. */
  private denying = new Set<string>();
  private sentIds = new Set<string>();
  // files pasted, dropped or picked, sent with the next question
  private attached: Attachment[] = [];
  private frame = 0;
  // the markup each message was last drawn with, so a redraw replaces only the messages that changed
  private drawn: string[] = [];
  // the user message being edited in place: its turn index and the text it had when the editor opened
  private editing: { i: number; text: string } | null = null;
  private idlers: (() => void)[] = [];
  // a question typed while a reply streams, sent when it ends
  private queued: { text: string; files: Attachment[] } | null = null;
  private modeOpen = false;
  /** The model the user picked in the + menu for this conversation; the loaded one while none is picked. */
  private picked = "";
  private plus: PopMenu | null = null;
  private gateEl: HTMLElement;

  constructor(readonly root: HTMLElement, private readonly opts: ConvoOptions) {
    root.innerHTML = `<div class="${opts.tools ? "scroll" : "pbody"}"><div class="thread"></div></div>`
      + `<div class="comp"><div class="gate" hidden></div><div class="dock" hidden></div><div class="box"><div class="queued" hidden></div><div class="atts"></div><textarea rows="1" aria-label="Message"></textarea>`
      + `<div class="row"><div class="left">${opts.tools ? `<div class="plusw"><button type="button" class="icon" data-plus aria-label="Add" title="Add">${ic("plus")}</button><div class="pm plusm"></div></div><div class="lrest"></div>` : ""}</div><span class="cnote"></span><button type="button" class="send" aria-label="Send"></button></div></div>`
      + `</div>`;
    this.scroller = root.firstElementChild as HTMLElement;
    this.thread = root.querySelector(".thread") as HTMLElement;
    this.ta = root.querySelector("textarea") as HTMLTextAreaElement;
    this.sendBtn = root.querySelector(".send") as HTMLButtonElement;
    this.left = (root.querySelector(".lrest") ?? root.querySelector(".left")) as HTMLElement;
    this.note = root.querySelector(".cnote") as HTMLElement;
    this.queuedEl = root.querySelector(".queued") as HTMLElement;
    this.att = root.querySelector(".atts") as HTMLElement;
    this.dock = root.querySelector(".dock") as HTMLElement;
    this.gateEl = root.querySelector(".gate") as HTMLElement;
    this.thread.addEventListener("input", (e) => {
      const ta = e.target as HTMLTextAreaElement;
      if (ta.matches(".me.editing textarea")) { this.growEdit(ta); this.editState(); }
    });
    this.thread.addEventListener("keydown", (e) => {
      if (!(e.target as HTMLElement).matches(".me.editing textarea")) return;
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); this.sendEdit(); }
      else if (e.key === "Escape") { e.preventDefault(); this.cancelEdit(); }
    });
    this.dock.addEventListener("click", (e) => {
      const b = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-allow]");
      if (b && !b.disabled) this.answer1(b.dataset.allow as string);
    });
    this.dock.addEventListener("keydown", (e) => {
      const t = e.target as HTMLElement;
      if (e.key === "Enter" && t.matches("[data-reason]")) { e.preventDefault(); this.answer1("send"); }
      else if (e.key === "Enter" && t.matches("[data-prefix]")) { e.preventDefault(); this.answer1("always"); }
    });
    // Enter allows the first card and Escape denies it, unless a field or a dialog has the keys
    document.addEventListener("keydown", (e) => {
      if ((e.key !== "Enter" && e.key !== "Escape") || this.dock.hidden || !this.visible() || document.querySelector(".dlg")) return;
      const t = e.target as HTMLElement;
      if (t.closest("input, textarea, select, [contenteditable]") || (t.closest("button") && e.key === "Enter")) return;
      e.preventDefault();
      this.answer1(e.key === "Enter" ? "once" : "send");
    });
    this.ta.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        void this.send();
      } else if (e.key === "Escape" && this.streaming) { e.preventDefault(); this.stop(); }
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
    this.att.addEventListener("click", (e) => {
      const x = (e.target as HTMLElement).closest<HTMLElement>("[data-unattach]");
      if (x) { this.attached.splice(Number(x.dataset.unattach), 1); this.drawAttached(); }
    });
    this.sendBtn.addEventListener("click", () => (this.streaming ? this.stop() : void this.send()));
    this.left.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      if (t.closest("[data-think]")) { this.thinkOpenMenu = !this.thinkOpenMenu; this.modeOpen = false; this.chrome(); return; }
      const lv = t.closest<HTMLElement>("[data-lv]");
      if (lv) { this.thinkOpenMenu = false; this.level = lv.dataset.lv as string; rememberLevel(this.chatId, this.level); this.chrome(); return; }
      if (t.closest("[data-mode]")) { this.modeOpen = !this.modeOpen; this.thinkOpenMenu = false; this.chrome(); return; }
      const m = t.closest<HTMLElement>("[data-m]");
      if (m) { this.modeOpen = false; this.opts.setMode?.(m.dataset.m as Mode); this.chrome(); }
    });
    document.addEventListener("click", (e) => {
      if ((this.modeOpen || this.thinkOpenMenu) && !(e.target as HTMLElement).closest(".modew")) { this.modeOpen = false; this.thinkOpenMenu = false; this.chrome(); }
    });
    if (opts.tools) {
      this.plus = new PopMenu({ menu: root.querySelector(".plusm") as HTMLElement, trigger: root.querySelector("[data-plus]") as HTMLElement, label: "Add to the chat", entries: () => this.plusEntries(), pick: (id) => this.plusPick(id) });
    }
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
    if (t.closest("[data-cfgall]")) {
      const pre = t.closest(".cfg")?.querySelector("pre");
      shell.go("settings", { config: pre?.dataset.raw ?? pre?.textContent ?? "" });
      return;
    }
    const shot = t.closest<HTMLElement>(".shot");
    if (shot) { lightbox((shot.querySelector("img") as HTMLImageElement).src); return; }
    const g = t.closest<HTMLElement>("[data-fold]");
    if (g) { const i = Number(g.dataset.fold); if (this.foldWork.has(i)) this.foldWork.delete(i); else this.foldWork.add(i); this.draw(); return; }
    const run = t.closest<HTMLElement>("[data-run]");
    if (run) { const id = run.dataset.run as string; this.openRuns.set(id, run.getAttribute("aria-expanded") !== "true"); this.draw(); return; }
    const th = t.closest<HTMLElement>("[data-thought]");
    if (t.closest("[data-anow]")) {
      const b = t.closest<HTMLButtonElement>("[data-anow]") as HTMLButtonElement;
      b.disabled = true;
      if (this.chatId) void api.agent.request("POST", `/a/v1/chats/${this.chatId}/answer_now`, {}).catch((x: Error) => { b.disabled = false; shell.toast(x.message); });
      return;
    }
    if (th) { const i = Number(th.dataset.thought); if (this.thinkOpen.has(i)) this.thinkOpen.delete(i); else this.thinkOpen.add(i); this.draw(); return; }
    const row = t.closest<HTMLButtonElement>("[data-row]");
    const img = t.closest<HTMLElement>("[data-img]");
    if (img) { this.opts.openFile?.(img.dataset.img as string); return; }
    if (row && !row.disabled) { const id = row.dataset.row as string; if (this.openRows.has(id)) this.openRows.delete(id); else this.openRows.add(id); this.draw(); return; }
    if (t.closest("[data-edit-cancel]")) { this.cancelEdit(); return; }
    if (t.closest("[data-edit-send]")) { this.sendEdit(); return; }
    const act = t.closest<HTMLElement>("[data-act]");
    if (act) { this.act(act.dataset.act as string, Number(act.dataset.i)); return; }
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
      this.followWrites(ev.from);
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

  /** A write or edit that just finished opens its file in Files, unless Changes or Salty is on screen. The patches of a
   * live turn only come here: a chat loaded from the list never does. */
  private followWrites(from: number): void {
    const files = appliedFiles(this.turns, from, this.opened);
    const path = files[files.length - 1];
    if (path && this.opts.openFile && mayOpenFiles(shell.current().page, shell.current().panel)) this.opts.openFile(path);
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

  /** The model the next question goes to: the one picked in the + menu while the server still lists it, else the loaded one. */
  model(): string {
    const list = Array.isArray(S.frame?.models) ? (S.frame?.models as { id?: string }[]) : [];
    return this.picked && list.some((m) => m.id === this.picked) ? this.picked : loadedModel();
  }

  private plusEntries(): PMEntry[] {
    return plusEntries(Array.isArray(S.frame?.models) ? (S.frame?.models as ServerModel[]) : [], this.model());
  }

  private plusPick(id: string): void {
    if (id.startsWith("model:")) { this.picked = id.slice(6); this.chrome(); }
    else if (id === "attach") void this.pickFiles();
    else if (id === "agent") void openAgentSettings();
  }

  /** Show a conversation of the agent: its turns, with this pane's per-conversation state reset. */
  load(id: string | null, turns: Turn[], streaming = false): void {
    this.chatId = id; this.level = chatLevel(id); this.picked = "";
    this.turns = turns; this.streaming = streaming; this.editing = null; this.opened.clear(); this.foldWork.clear(); this.denying.clear(); this.thinkClock.clear(); this.openRows.clear(); this.thinkOpen.clear(); this.openRuns.clear();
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
    const model = this.model();
    // a message typed while the model loads waits for it, like one typed during a reply
    const can = !!model || !!this.opts.own || !!modelComing();
    this.sendBtn.disabled = !this.streaming && (!can || !this.dock.hidden || !!this.opts.blocked?.() || (!this.ta.value.trim() && !this.attached.length));
  }

  /** Redraw what depends on the machine: the placeholder, the composer's controls and the context used. */
  /** The thinking picker: the picked level's name ("Thinking" while the template's default holds), and a menu of the
   * engine's levels for the model with a line each. None without a model. */
  private thinkPicker(): string {
    const model = this.model(), ls = levels(model, S.frame);
    if (!ls) return "";
    const cur = fit(model, S.frame, this.level), l = ls.find((x) => x.id === cur);
    const word = !l ? "Thinking" : l.id === "off" ? "No thinking" : l.id === "on" ? "Thinking on" : l.name;
    return `<div class="modew"><button type="button" class="proj" data-think aria-haspopup="true" aria-expanded="${this.thinkOpenMenu}" title="How long it thinks">${ic("bulb")}${esc(word)}</button>`
      + `<div class="pop"${this.thinkOpenMenu ? "" : " hidden"}>${ls.map((x) => `<button type="button" data-lv="${x.id}"${x.id === cur ? ' aria-current="true"' : ""}>${ic("bulb")}<span><b>${esc(x.name)}</b>${esc(x.says)}</span></button>`).join("")}</div></div>`;
  }

  chrome(): void {
    const model = this.model();
    const held = !this.dock.hidden, blocked = held ? null : this.opts.blocked?.() ?? null;
    this.ta.disabled = held || !!blocked;
    this.ta.placeholder = held ? "Answer the request above first" : blocked ?? this.opts.placeholder(this.model());
    const gate = this.turns.length ? this.opts.gate?.() ?? "" : "";
    if (this.gateEl.innerHTML !== gate) this.gateEl.innerHTML = gate;
    this.gateEl.hidden = !gate;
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
      this.left.innerHTML = `<div class="modew"><button type="button" class="proj" data-mode aria-haspopup="true" aria-expanded="${this.modeOpen}">${ic(MODES[cur].icon)}${esc(MODES[cur].name)}</button>`
        + `<div class="pop"${this.modeOpen ? "" : " hidden"}>${(Object.keys(MODES) as Mode[]).map((k) => `<button type="button" data-m="${k}"${k === cur ? ' aria-current="true"' : ""}>${ic(MODES[k].icon)}<span><b>${esc(MODES[k].name)}</b>${esc(MODES[k].says)}</span></button>`).join("")}</div></div>`
        + this.thinkPicker();
    }
    this.plus?.redraw();
    const ctx = num(S.frame?.engine?.max_context) ? S.frame?.engine?.max_context : 0;
    const counted = usedTokens(this.turns);
    const used = counted || Math.ceil(this.turns.reduce((n, t) => n + (t.content || "").length + (t.reasoning || "").length, 0) / 4);
    // the ring shows once the agent has said where it compacts
    const compactAt = agentCompactAt(() => api.agent.request("GET", "/a/v1/hello"), () => this.chrome());
    if (ctx && this.turns.length && compactAt != null) {
      const r = ring(used, ctx, !!counted, compactAt), C = 2 * Math.PI * 6;
      this.note.innerHTML = `<svg class="ring${r.amber ? " hot" : ""}" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6"/><circle class="fill" cx="8" cy="8" r="6" stroke-dasharray="${(r.frac * C).toFixed(2)} ${C.toFixed(2)}" transform="rotate(-90 8 8)"/></svg>${r.label}`
        + `<span class="cpop"><b>${esc(r.tip)}</b>${esc(r.limit)}</span>`;
    } else this.note.textContent = "";
  }

  /** A message action: edit, resend, regenerate, branch or copy, on the message at turn index `i`. */
  private act(what: string, i: number): void {
    if (this.streaming && what !== "copy") return;
    if (what === "edit") {
      this.editing = { i, text: this.turns[i].content };
      this.draw();
      const ta = this.thread.querySelector<HTMLTextAreaElement>(".me.editing textarea");
      if (ta) { this.growEdit(ta); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); }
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

  private growEdit(ta: HTMLTextAreaElement): void {
    ta.style.height = "auto";
    ta.style.height = `${Math.min(ta.scrollHeight, 360)}px`;
  }

  /** Send is for a changed, non-empty question (or one that has files). */
  private editState(): void {
    const ta = this.thread.querySelector<HTMLTextAreaElement>(".me.editing textarea");
    const b = this.thread.querySelector<HTMLButtonElement>("[data-edit-send]");
    if (!ta || !b || !this.editing) return;
    const v = ta.value.trim();
    b.disabled = v === this.editing.text.trim() || (!v && !(this.turns[this.editing.i].files || []).length);
  }

  private cancelEdit(): void { this.editing = null; this.draw(); }

  private sendEdit(): void {
    const ta = this.thread.querySelector<HTMLTextAreaElement>(".me.editing textarea");
    const e = this.editing;
    if (!ta || !e || this.thread.querySelector<HTMLButtonElement>("[data-edit-send]")?.disabled) return;
    const files = this.turns[e.i].files || [];
    this.editing = null;
    void this.send(ta.value.trim(), files, e.i);
  }

  /** The held edits and commands, oldest first. */
  private held(): NonNullable<Turn["pending"]>[] { return heldOf(this.turns); }

  /** Held edits and commands dock above the composer as cards, the first one active, the rest queued behind it as
   * one line each. The field waits until they are answered. Redrawn only when the cards change, so a typed reason or
   * prefix stays. */
  private drawDock(): void {
    const held = this.held();
    for (const id of [...this.sentIds]) if (!held.some((p) => p.id === id)) this.sentIds.delete(id);
    const key = held.map((p) => `${p.id}:${this.denying.has(p.id) ? 1 : 0}:${this.sentIds.has(p.id) ? 1 : 0}`).join(",");
    const was = this.dock.hidden;
    this.dock.hidden = !held.length;
    if (was !== this.dock.hidden) this.chrome();
    if (key === this.dockKey) return;
    const focused = (document.activeElement as HTMLElement | null)?.closest?.(".dock [data-reason]") ? "reason" : "";
    this.dockKey = key;
    this.dock.innerHTML = held.map((p, k) => {
      const edit = p.kind === "edit";
      const title = edit ? (p.create ? "Wants to create a file" : "Wants to change a file") : "Wants to run a command";
      if (k > 0) {
        return `<div class="pcard later">${ic("hand")}<b>${title}</b><code>${esc(edit ? p.path || "" : p.command || "")}</code></div>`;
      }
      const off = this.sentIds.has(p.id) ? " disabled" : "";
      const target = edit
        ? `<div class="pfile"><code>${esc(p.path || "")}</code><em>${counts(p.added ?? 0, p.removed ?? 0)}</em></div><div class="diff">${diffRows(p.diff || "")}</div>`
        : `<div class="term">${esc(p.command || "")}</div>`;
      const always = !edit && p.prefix
        ? `<button type="button" class="btn" data-allow="always"${off}>Allow always</button><input class="pin mono" data-prefix value="${esc(p.prefix)}" aria-label="Commands that start with this run without asking" title="Commands that start with this run without asking in this folder"${off}>`
        : "";
      const reason = this.denying.has(p.id)
        ? `<div class="pacts"><input class="pin" data-reason placeholder="Reason, optional" aria-label="Why you deny it"${off}><button type="button" class="btn" data-allow="send"${off}>Deny</button></div>`
        : "";
      return `<div class="pcard" data-pid="${esc(p.id)}"><div class="phead">${ic("hand")}<b>${title}</b>${held.length > 1 ? `<span>1 of ${held.length}</span>` : ""}</div>${target}`
        + `<div class="pacts"><button type="button" class="btn primary" data-allow="once"${off}>Allow once</button>${always}`
        + `${this.denying.has(p.id) ? "" : `<button type="button" class="btn bare deny" data-allow="deny"${off}>Deny</button>`}</div>${reason}</div>`;
    }).join("");
    if (focused || this.denying.size) (this.dock.querySelector("[data-reason]") as HTMLInputElement | null)?.focus();
  }

  /** Answer the first card: allow once, allow always (with its prefix), open Deny's reason, or send the denial. */
  private answer1(how: string): void {
    const p = this.held()[0];
    if (!p || this.sentIds.has(p.id) || !this.chatId) return;
    if (how === "deny") { this.denying.add(p.id); this.drawDock(); return; }
    const card = this.dock.querySelector(".pcard:not(.later)");
    const body: Record<string, unknown> = { id: p.id, approve: how !== "send" };
    if (how === "always") body.prefix = (card?.querySelector("[data-prefix]") as HTMLInputElement | null)?.value ?? p.prefix;
    if (how === "send") body.reason = ((card?.querySelector("[data-reason]") as HTMLInputElement | null)?.value ?? "").trim();
    this.sentIds.add(p.id);
    this.drawDock();
    void api.agent.request("POST", `/a/v1/chats/${this.chatId}/decide`, body).then(() => { this.denying.delete(p.id); }, (e) => {
      this.sentIds.delete(p.id);
      this.drawDock();
      shell.toast((e as Error).message);
    });
  }

  /** Whether this pane is on screen (a dialog for a chat that is not shown would be out of place). */
  private visible(): boolean {
    return this.root.isConnected && this.root.getClientRects().length > 0;
  }

  /** The index after the message that starts at `i`: a question alone, or an answer with its tool rounds. */
  private groupEnd(i: number): number {
    if (this.turns[i]?.role === "user") return i + 1;
    let j = i;
    while (j < this.turns.length && this.turns[j].role !== "user") j++;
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

  /** The attach button: our picker on this computer, then each file read through the agent. */
  private async pickFiles(): Promise<void> {
    const picks = await pickMany({ mode: "file", side: "local", multi: true, title: "Pick files to attach", yes: "Attach" });
    if (!picks) return;
    const files: File[] = [];
    for (const p of picks) {
      try {
        const r = (await api.agent.request("GET", `/a/v1/fs/read?path=${encodeURIComponent(p.path)}`)) as { name: string; mime: string; base64: string };
        files.push(new File([Uint8Array.from(atob(r.base64), (c) => c.charCodeAt(0))], r.name, { type: r.mime }));
      } catch (e) {
        shell.toast(errText(e));
      }
    }
    if (files.length) await this.attach(files);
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
    if (this.opts.blocked?.()) return;
    if (this.streaming || (!this.model() && !this.opts.own && modelComing())) {
      // typing never waits on the model: the question goes as soon as this reply ends, or the model is in
      this.queued = { text, files };
      this.ta.value = ""; this.resize();
      if (files === this.attached) { this.attached = []; this.drawAttached(); }
      this.chrome();
      return;
    }
    const model = this.model();
    if (!model && !this.opts.own) return;
    this.ta.value = ""; this.resize();
    if (files === this.attached) { this.attached = []; this.drawAttached(); }
    this.streaming = true;
    this.chrome(); this.draw(); this.opts.changed?.();
    try {
      const id = await this.opts.ensureChat();
      if (this.chatId !== id && this.level) rememberLevel(id, this.level);
      this.chatId = id;
      const ctx = S.frame?.engine?.max_context;
      await api.agent.request("POST", `/a/v1/chats/${id}/send`, {
        text, files, from, agent: this.opts.kind(), model, ...(this.opts.tools && think(model, S.frame, this.level) ? { think: think(model, S.frame, this.level) } : {}),
        mode: this.opts.mode?.() ?? "ask", max_context: num(ctx) ? ctx : 0, vision: takesImages(model, S.frame), tz_min: new Date().getTimezoneOffset(),
      }, true);
    } catch (e) {
      this.streaming = false;
      shell.toast((e as Error).message);
      this.chrome(); this.draw(); this.opts.changed?.();
    }
  }

  private resize(): void {
    this.ta.style.height = "";
    if (this.ta.scrollHeight > this.ta.clientHeight) this.ta.style.height = `${Math.min(this.ta.scrollHeight, 200)}px`;
  }

  private schedule(): void {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => { this.frame = 0; this.draw(); this.chrome(); });
  }

  /** One tool call as a quiet step: an icon by kind (the loader while it runs), the verb, the target and its outcome.
   * A done step opens to its diff, output or result; a running command streams its output below. */
  private stepRow(c: ToolCall, res: Turn | undefined): string {
    const r = rowFor(this.opts.kind(), c, this.opts.folder?.() ?? "");
    const waits = !!res?.pending && !res.decided;
    const running = !res?.content && !waits;
    const failed = !!res?.content.startsWith("Error");
    const denied = res?.decided === "denied";
    // a held or failed step reads as what it would do (it did not happen), a running one as what it does, and a denied one says so
    const verb = waits || failed ? r.ask ?? r.verb : running ? r.doing : denied ? `Denied: ${(r.ask ?? r.verb).toLowerCase()}` : r.verb;
    const meta = waits ? "Waiting for you" : running || denied ? "" : failed ? "error" : res?.edit ? counts(res.edit.added, res.edit.removed)
      : esc([res?.note, res?.compacted ? "shortened" : ""].filter(Boolean).join(" · "));
    const steps = res?.steps ?? [];
    const nested = steps.map((s) => this.stepRow({ ...s.call, id: `${c.id}/${s.call.id}` }, s.res ?? undefined)).join("");
    const detail = c.function.name === "task" && (nested || (res?.content && !failed)) ? `${nested ? `<div class="subs">${nested}</div>` : ""}${res?.content && !failed ? `<div class="tdoc">${render(clip(res.content))}</div>` : ""}`
      : res?.image && !failed ? `<div class="thumb"><img src="${esc(res.image)}" alt="${esc(r.arg)}"></div>` : res?.edit?.diff ? `<div class="diff">${diffRows(res.edit.diff)}</div>`
      : c.function.name === "run" && res?.output != null ? `<div class="term">${esc(`$ ${res.command ?? r.arg}\n${res.output}`.trimEnd())}</div>`
        // documentation and a subagent's answer are prose: markdown in the text face; everything else is output, in mono
        : res?.content && PROSE.has(c.function.name) && !failed ? `<div class="tdoc">${render(clip(res.content))}</div>`
          : res?.content ? `<div class="term">${esc(clip(res.content))}</div>` : "";
    // a written or edited image or page opens in the Files panel's viewer
    const image = (c.function.name === "edit" || c.function.name === "write") && !running && !failed && !denied && !waits && !!this.opts.openFile && (IMAGE.test(r.arg) || HTML.test(r.arg)) ? r.arg : "";
    if (image) {
      return `<div class="st"><button type="button" class="srow" data-img="${esc(image)}" title="Open in Files">${ic(r.icon)}`
        + `<span>${esc(verb)} <code>${esc(r.arg)}</code></span><em>${meta}</em>${ic(HTML.test(image) ? "eye" : "image", "chev")}</button></div>`;
    }
    const live = running && c.function.name === "task" && steps.length > 0;
    const can = (!running || live) && !!detail;
    // a command shows its output while it runs, and a subagent its steps
    const open = (running && c.function.name === "run" && !!res?.output) || live || (can && this.openRows.has(c.id));
    return `<div class="st"><button type="button" class="srow${open ? " open" : ""}${denied ? " denied" : ""}" data-row="${esc(c.id)}"${can ? "" : " disabled"}>${running ? hexLoad(14) : ic(r.icon)}`
      + `<span>${esc(verb)}${r.arg ? ` <code>${esc(r.arg)}</code>` : ""}</span><em${failed ? ' class="bad"' : waits ? ' class="wait"' : ""}>${meta}</em>${ic("chev", `chev${can ? "" : " ghost"}`)}</button>`
      + (open ? `<div class="sdet">${detail}</div>` : "") + `</div>`;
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
    if (this.editing && (this.streaming || this.turns[this.editing.i]?.role !== "user")) this.editing = null;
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
    this.thread.classList.toggle("streaming", this.streaming);
    this.drawDock();
    this.fillLive();
    // follow the bottom only while the reader is there
    if (stick) this.scroller.scrollTop = this.scroller.scrollHeight;
  }

  /** Bring the streaming answer up to date without redrawing it: blocks that are finished (before the last blank line
   * outside a code block) are rendered once and appended; only the unfinished last block is rendered again. An open
   * thought gets its text. The full render replaces all of it when the reply ends. */
  private fillLive(): void {
    const msg = this.streaming ? this.thread.lastElementChild : null;
    const el = msg?.querySelector(".ai.body[data-live]") ?? null;
    const tb = msg?.querySelector("[data-tlive]");
    if (tb && tb.textContent !== this.liveText.think) tb.textContent = this.liveText.think;
    if (!el) { this.live.el = null; return; }
    if (this.live.el !== el) {
      this.live = { el, settled: "", tail: "", think: "" };
      el.innerHTML = '<div class="settled"></div><div class="tail"></div>';
    }
    const text = this.liveText.body, cut = settledEnd(text);
    const settled = text.slice(0, cut), tail = text.slice(cut);
    const [s, t] = [el.firstElementChild as Element, el.lastElementChild as Element];
    if (settled !== this.live.settled) {
      if (this.live.settled && settled.startsWith(this.live.settled)) s.insertAdjacentHTML("beforeend", render(settled.slice(this.live.settled.length)));
      else s.innerHTML = render(settled);
      this.live.settled = settled;
    }
    if (tail !== this.live.tail || !t.querySelector(".caret")) {
      t.innerHTML = tail ? render(tail) : "";
      this.live.tail = tail;
      const end = t.firstElementChild ? deepestLast(t) : t;
      end.insertAdjacentHTML("beforeend", '<span class="caret"></span>');
    }
  }

  private question(t: Turn, i: number): string {
    const files = (t.files || []).map((a) => a.image
      ? `<button type="button" class="shot" aria-label="Open ${esc(a.name)}"><img src="${esc(a.image)}" alt="${esc(a.name)}"></button>`
      : `<div class="fcard">${ic("file")}<div><b>${esc(a.name)}</b><span>${esc(kb(a.size))}${a.text ? ` · ${((a.text.match(/\n/g)?.length ?? 0) + 1).toLocaleString("en-US")} lines` : ""}</span></div></div>`).join("");
    if (this.editing?.i === i) {
      return `<div class="msg u"><div class="me editing">${files}<textarea rows="1" aria-label="Edit your question">${esc(this.editing.text)}</textarea></div>`
        + `<div class="erow"><span>Sends again; the reply and everything after it are replaced.</span><button type="button" class="btn bare" data-edit-cancel>Cancel</button>`
        + `<button type="button" class="btn primary" data-edit-send disabled>Send</button></div></div>`;
    }
    return `<div class="msg u"><div class="me">${files}${t.content ? `<p>${esc(t.content)}</p>` : ""}</div>`
      + (`<div class="acts"><button type="button" data-act="edit" data-i="${i}" aria-label="Edit" title="Edit">${ic("edit")}</button><button type="button" data-act="copy" data-i="${i}" aria-label="Copy" title="Copy">${ic("copy")}</button></div>`) + `</div>`;
  }

  /** An answer: one fold on top holding everything the model did before it, in order (see grouping.ts), then the steps
   * waiting on the person and the answer itself with its meta line. Held actions are cards docked above the composer. */
  private answer(i: number, j: number): string {
    const group = this.turns.slice(i, j);
    const answer = group.filter((x) => x.role === "assistant").pop() as Turn;
    const live = this.streaming && j === this.turns.length;
    const items = itemsOf(group, i, live);
    const g = groupItems(items, live);
    this.clock(items, live);
    const waiting = items.some((x) => x.kind === "step" && x.pending);
    const steps = items.filter((x) => x.kind === "step").length;
    let h = g.fold.length ? this.fold(i, g, group.find((x) => num(x.took))?.took, live && !waiting) : "";
    let body = "";
    for (const x of g.rest) {
      if (x.kind === "step") h += this.stepRow(x.call, x.res);
      else if (x.kind === "text" && x.answer) body = x.text;
      else if (x.kind === "text") h += `<div class="ai body">${render(x.text)}</div>`;
    }
    if (live) this.liveText = { body, think: items.reduce((t, x) => (x.kind === "thought" && x.thinking ? x.text : t), "") };
    if (live && !waiting) {
      // the answer's block exists from its first character; fillLive puts the text in
      if (body) h += `<div class="ai body" data-live></div>`;
    } else if (body || answer.error || answer.stopped || answer.stats) {
      const q = this.turns.slice(0, i).reverse().find((x) => x.role === "user");
      const images = q?.files?.filter((f) => f.image).length ?? 0, files = (q?.files?.length ?? 0) - images;
      const extra = [steps ? `${steps} tool call${steps === 1 ? "" : "s"}` : "", images ? `${images} image${images === 1 ? "" : "s"}` : "", files ? `${files} file${files === 1 ? "" : "s"}` : "", answer.stopped ? "stopped" : ""];
      const meta = live ? "" : metaLine(answer.stats || "", extra.filter(Boolean));
      const retry = answer.error || answer.stopped ? "Retry" : "Regenerate";
      const acts = !live && !this.streaming && !this.opts.own
        ? `<div class="acts${answer.error || answer.stopped ? " show" : ""}"><button type="button" data-act="copy" data-i="${i}" aria-label="Copy" title="Copy">${ic("copy")}</button>`
          + `<button type="button" data-act="regen" data-i="${i}" aria-label="${retry}" title="${retry}">${ic("redo")}</button>`
          + `${this.opts.branch ? `<button type="button" data-act="branch" data-i="${i}" aria-label="Branch from here" title="Branch from here">${ic("fork")}</button>` : ""}</div>`
        : "";
      h += `<div class="ai body">${body ? render(body) : ""}`
        + `${answer.error ? `<div class="err">${esc(answer.error)}</div>` : ""}${meta ? `<div class="meta">${meta}</div>` : ""}${acts}</div>`;
    }
    return `<div class="msg a">${h}</div>`;
  }

  /** Start and stop the on-screen clock of each thought: it runs while the thought is being written. */
  private clock(items: Item[], live: boolean): void {
    for (const x of items) {
      if (x.kind !== "thought") continue;
      const c = this.thinkClock.get(x.at);
      if (x.thinking && !c) this.thinkClock.set(x.at, { from: performance.now() });
      else if (c && !c.to && (!x.thinking || !live)) c.to = performance.now();
    }
  }

  /** A thought's seconds on screen once it ended, 0 when it was not watched (a chat loaded from the list). */
  private secs(at: number): number {
    const c = this.thinkClock.get(at);
    return c?.to ? (c.to - c.from) / 1000 : 0;
  }

  /** The fold: one line, collapsed by default. While the turn works the line says what it does now (the newest running
   * step, or "Thinking" with Answer now); once it rests, "Worked for N s · K steps", or "Thought for N s" for a turn that
   * only thought, whose line opens straight to the thought. Opened, it reads in order: notes as text, and runs of steps
   * and thoughts as rows that open in place (a fold of nothing but steps lists them). */
  private fold(i: number, g: Grouped, took: number | undefined, active: boolean): string {
    const only = g.fold.length === 1 && g.fold[0].kind === "thought" ? g.fold[0] : null;
    const now = active ? nowItem(g.fold) : undefined;
    const count = only ? "" : `<em>${stepCount(g.fold)} step${stepCount(g.fold) === 1 ? "" : "s"}</em>`;
    let line: string;
    if (now?.kind === "step") {
      const r = rowFor(this.opts.kind(), now.call, this.opts.folder?.() ?? "");
      line = `${hexLoad(14)}<span>${esc(r.doing)}${r.arg ? ` <code>${esc(r.arg)}</code>` : ""}</span>${count}`;
    } else if (now) line = `${hexLoad(14)}<span>Thinking</span>${count}`;
    else if (active && !g.rest.some((x) => x.kind === "text")) line = `${hexLoad(14)}<span>Working</span>${count}`;
    else line = `${ic("chev")}<span>${esc(foldLabel(g.fold, took, (at) => this.secs(at)))}</span>`;
    const anow = now?.kind === "thought" && this.opts.tools ? `<button type="button" class="anow" data-anow>Answer now</button>` : "";
    const open = only ? this.thinkOpen.has(only.at) : this.foldWork.has(i);
    const head = `<div class="fhead"><button type="button" class="ghead" ${only ? `data-thought="${only.at}"` : `data-fold="${i}"`} aria-expanded="${open}">${line}</button>${anow}</div>`;
    let list = "";
    if (open && only) list = this.thoughtText(only);
    else if (open && !grouped(g.entries)) list = g.fold.map((x) => this.itemRow(x)).join("");
    else if (open) {
      list = g.entries.map((e) => {
        if (e.kind === "note") return `<div class="ai gsay">${render(e.item.kind === "text" ? e.item.text : "")}</div>`;
        if (e.items.length === 1) return this.itemRow(e.items[0]);
        const o = runOpen(g, e.id, this.openRuns);
        const names = [...new Set(e.items.flatMap((x) => (x.kind === "step" ? [rowFor(this.opts.kind(), x.call, this.opts.folder?.() ?? "").verb] : [])))].join(", ");
        return `<div class="st"><button type="button" class="srow${o ? " open" : ""}" data-run="${esc(e.id)}" aria-expanded="${o}">${ic("stack")}`
          + `<span>${esc(runLabel(e.items))}</span><em>${esc(names)}</em>${ic("chev", "chev")}</button>`
          + (o ? `<div class="grun">${e.items.map((x) => this.itemRow(x)).join("")}</div>` : "") + `</div>`;
      }).join("");
    }
    return `<div class="steps${open ? " open" : ""}">${head}${open ? `<div class="glist">${list}</div>` : ""}</div>`;
  }

  /** A thought's text; while it is written fillLive puts it in, so the box keeps its scroll. */
  private thoughtText(x: Item): string {
    if (x.kind !== "thought") return "";
    return x.thinking ? `<div class="tthink" data-tlive></div>` : `<div class="tthink">${esc(x.text)}</div>`;
  }

  /** A step or a thought inside the fold. A thought opens to its text ("Thinking" with the loader while it runs). */
  private itemRow(x: Item): string {
    if (x.kind === "step") return this.stepRow(x.call, x.res);
    if (x.kind !== "thought") return "";
    const open = this.thinkOpen.has(x.at);
    return `<div class="st"><button type="button" class="srow${open ? " open" : ""}" data-thought="${x.at}" aria-expanded="${open}">${x.thinking ? hexLoad(14) : ic("bulb")}`
      + `<span>${esc(thoughtLabel(x.thinking, this.secs(x.at)))}</span><em></em>${ic("chev", "chev")}</button>`
      + (open ? `<div class="sdet">${this.thoughtText(x)}</div>` : "") + `</div>`;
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

/** Where the finished part of streamed markdown ends: after its last blank line outside a code block. */
export function settledEnd(text: string): number {
  let fence = false, at = 0, pos = 0;
  for (const line of text.split("\n")) {
    const next = pos + line.length + 1;
    if (/^\s*(```|~~~)/.test(line)) fence = !fence;
    else if (!fence && !line.trim() && next <= text.length) at = next;
    pos = next;
  }
  return at;
}

/** Where the caret goes in the streamed text: the last block's deepest last inline element. */
function deepestLast(el: Element): Element {
  let e = el;
  while (e.lastElementChild && !["PRE", "TABLE", "DIV", "BUTTON"].includes(e.lastElementChild.tagName)) e = e.lastElementChild;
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

