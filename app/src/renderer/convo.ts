// One conversation pane: the messages, streamed from the machine's loaded model, and the composer. The Chat page and the
// Salty drawer each hold one; an agent (Salty, or the workspace of a chat's folder) adds its prompt and tools.
import type { ChatEvent, ToolCall } from "../shared/api";
import { diffLines, esc, ICON, num } from "./dom";
import { render, split } from "./markdown";
import { calls, compact, run, toolDeltas, usedTokens, type Agent, type ExecContext, type Round, type Turn } from "./agent";
import { bestHeading, plainLine, type DocHit } from "./salty";
import { api, loadedModel, req, S } from "./store";
import { decideAction, denyAll } from "./work";
import { modelEntry } from "./entry";
import { shell } from "./views/view";

export interface ConvoOptions {
  /** The agent for the next question, or null for plain chat. */
  agent: () => Agent | null;
  /** Without a loaded model, answer from the docs (Salty's book mode). */
  book?: boolean;
  placeholder: () => string;
  /** Markup shown while the conversation is empty. */
  empty: () => string;
  /** Called when a turn starts or ends, so the owner can redraw its header. */
  changed?: () => void;
}

export class Convo {
  turns: Turn[] = [];
  streaming = false;
  think = true;
  // the streams in flight: the chat's own round and any helpers running beside it
  private chatIds = new Set<number>();
  private stopping = false;
  private openWork = new Set<number>();
  private readonly msgs: HTMLElement;
  private readonly ta: HTMLTextAreaElement;
  private readonly sendBtn: HTMLButtonElement;
  private readonly tgl: HTMLElement;
  private frame = 0;

  constructor(readonly root: HTMLElement, private readonly opts: ConvoOptions) {
    root.innerHTML = `<div class="msgs"></div><div class="cin"><textarea rows="1"></textarea><button type="button" class="btn">Send</button></div><div class="tgl"></div>`;
    this.msgs = root.querySelector(".msgs") as HTMLElement;
    this.ta = root.querySelector("textarea") as HTMLTextAreaElement;
    this.sendBtn = root.querySelector(".cin .btn") as HTMLButtonElement;
    this.tgl = root.querySelector(".tgl") as HTMLElement;
    this.ta.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); void this.send(); }
    });
    this.ta.addEventListener("input", () => this.resize());
    this.sendBtn.addEventListener("click", () => (this.streaming ? this.stop() : void this.send()));
    this.tgl.addEventListener("click", (e) => {
      if ((e.target as HTMLElement).closest("[data-think]")) { this.think = !this.think; this.chrome(); }
    });
    this.msgs.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      const copy = t.closest<HTMLElement>("[data-copy]");
      if (copy) { void navigator.clipboard.writeText(copy.closest(".cc")?.querySelector("pre")?.textContent || ""); return; }
      if (t.closest("[data-entry]")) { const entry = modelEntry(t.closest(".cc")?.querySelector("pre")?.textContent || ""); if (entry) shell.go("settings", { entry }); return; }
      const w = t.closest<HTMLElement>("[data-work]");
      if (w) { const i = Number(w.dataset.work); if (this.openWork.has(i)) this.openWork.delete(i); else this.openWork.add(i); this.draw(); }
      const doc = t.closest<HTMLElement>("[data-doc]");
      if (doc) { void this.openDoc(doc.dataset.doc as string, doc.dataset.heading as string); return; }
      const dec = t.closest<HTMLElement>("[data-decide]");
      if (dec) { decideAction(dec.dataset.decide as string, dec.dataset.approve !== undefined, dec.dataset.always !== undefined); return; }
      const ext = t.closest<HTMLAnchorElement>("a[data-ext]");
      if (ext) e.preventDefault();
    });
    this.chrome();
    this.draw();
  }

  focus(): void { this.ta.focus(); }

  clear(): void {
    this.stop();
    this.turns = []; this.openWork.clear();
    this.draw(); this.chrome();
  }

  /** Redraw what depends on the machine: the placeholder, the send button and the empty state. */
  chrome(): void {
    const model = loadedModel();
    this.ta.placeholder = this.opts.placeholder();
    this.sendBtn.textContent = this.streaming ? "Stop" : "Send";
    this.sendBtn.disabled = !this.streaming && !model && !this.opts.book;
    const ctx = num(S.frame?.engine?.max_context) ? S.frame?.engine?.max_context : 0;
    const counted = usedTokens(this.turns);
    const used = counted || Math.ceil(this.turns.reduce((n, t) => n + (t.content || "").length + (t.reasoning || "").length, 0) / 4);
    this.tgl.innerHTML = `<button type="button" data-think class="${this.think ? "on" : ""}">Thinking</button>`
      + (this.opts.book ? `<span class="acc">Salty</span>` : `${this.opts.agent()?.mode ? `<span>${esc(this.opts.agent()?.mode as string)}</span>` : ""}<span>Sampling: the model's own</span>`)
      + (ctx ? `<span class="r">${counted ? "" : "~"}${used >= 1000 ? `${(used / 1000).toFixed(1)}K` : used} / ${ctx >= 1000 ? `${Math.round(ctx / 1000)}K` : ctx}</span>` : "");
  }

  stop(): void {
    if (!this.streaming) return;
    this.stopping = true;
    denyAll();
    this.chatIds.forEach((id) => void api.chat.abort(id));
  }

  async send(text = this.ta.value.trim()): Promise<void> {
    if (!text || this.streaming) return;
    const model = loadedModel();
    if (!model && !this.opts.book) return;
    this.ta.value = ""; this.resize();
    this.turns.push({ role: "user", content: text });
    if (!model) {
      await this.book(text);
      return;
    }
    this.streaming = true; this.stopping = false;
    this.chrome(); this.draw(); this.opts.changed?.();
    const agent = this.opts.agent();
    await run({
      turns: this.turns, agent,
      stream: (m, sent, last) => this.round(model, agent, m, sent, last),
      exec: (c, t) => (agent as Agent).exec(c, t, this.context(model)),
      prepare: () => { if (compact(this.turns, num(S.frame?.engine?.max_context) ? (S.frame?.engine?.max_context as number) : 0)) this.chrome(); },
      changed: () => this.draw(),
    });
    this.streaming = false; this.chatIds.clear();
    this.chrome(); this.draw(); this.opts.changed?.();
  }

  /** Book mode: no model is loaded, so Salty answers from the docs alone, as a list of the matching sections. */
  private async book(q: string): Promise<void> {
    const m: Turn = { role: "assistant", content: "", query: q, alone: true };
    this.turns.push(m);
    try {
      const r = await req<{ results?: DocHit[] }>("GET", `/m/v1/docs/search?q=${encodeURIComponent(q)}`);
      m.hits = (r.results || []).slice(0, 6);
    } catch (e) {
      m.error = (e as Error).message;
    }
    this.draw(); this.chrome();
  }

  /** Open one docs section from a book-mode list: its text arrives as Salty's next turn. */
  private async openDoc(path: string, heading: string): Promise<void> {
    const r = await req<{ content?: string; error?: string }>("GET", `/m/v1/docs/read?path=${encodeURIComponent(path)}&section=${encodeURIComponent(heading)}`).catch((e: Error): { content?: string; error?: string } => ({ error: e.message }));
    this.turns.push({ role: "assistant", alone: true, content: r.content ?? "", error: r.error, stats: `docs/${path} · ${heading}` });
    this.draw();
    // a section is read from its top
    const last = this.msgs.lastElementChild as HTMLElement | null;
    if (last) this.msgs.scrollTop = last.offsetTop - this.msgs.offsetTop - 12;
  }

  private round(model: string, agent: Agent | null, m: Turn, sent: Turn[], last: boolean): Promise<Round> {
    const body: Record<string, unknown> = {
      model, messages: sent, stream_options: { include_usage: true }, chat_template_kwargs: { enable_thinking: this.think },
    };
    if (!this.think) body.reasoning_effort = "none";
    if (agent && !last) body.tools = agent.tools;
    const acc: ToolCall[] = [];
    const t0 = performance.now();
    let first = 0, end = 0, chunks = 0, finish = "";
    let usage: { completion_tokens?: number; prompt_tokens?: number } | null = null;
    return new Promise<Round>((resolve, reject) => {
      const onEvent = (ev: ChatEvent): void => {
        if (ev.type === "chunk") {
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          const d = ev.data as any;
          if (d?.usage) usage = d.usage;
          const ch = d?.choices?.[0];
          if (ch?.finish_reason) finish = ch.finish_reason;
          const dl = ch?.delta;
          if (!dl) return;
          if (dl.tool_calls) toolDeltas(acc, dl.tool_calls);
          const rc = dl.reasoning_content || dl.reasoning || "";
          if (!rc && !dl.content && !dl.tool_calls) return;
          if (!first) first = performance.now();
          end = performance.now(); chunks++;
          if (rc) m.reasoning = (m.reasoning || "") + rc;
          if (dl.content) m.content += dl.content;
          this.schedule();
          return;
        }
        const n = usage?.completion_tokens ?? chunks;
        if (usage?.prompt_tokens != null) m.usage = { prompt: usage.prompt_tokens, completion: usage.completion_tokens ?? n };
        const rate = first && end > first && n > 1 ? (n - 1) / ((end - first) / 1000) : 0;
        m.stats = [rate ? `${Math.round(rate)} tok/s` : "", first ? `${((first - t0) / 1000).toFixed(2)} s to first token` : "", n ? `${n} tokens` : ""].filter(Boolean).join(" · ");
        if (this.stopping) { const e = new Error("stopped"); e.name = "AbortError"; reject(e); }
        else if (ev.type === "done") resolve({ finish, calls: calls(acc) });
        else reject(new Error(ev.error));
      };
      api.chat.start({ ...body, messages: sent }, (ev) => { if (ev.type !== "chunk") this.chatIds.delete(ev.id); onEvent(ev); })
        .then((id) => { this.chatIds.add(id); if (this.stopping) void api.chat.abort(id); }, reject);
    });
  }

  private resize(): void {
    this.ta.style.height = "auto";
    this.ta.style.height = `${Math.min(this.ta.scrollHeight, 200)}px`;
  }

  private schedule(): void {
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => { this.frame = 0; this.draw(); });
  }

  /** The context calls run in: redraw, and ask a helper agent on the same model, out of sight of this chat. */
  private context(model: string): ExecContext {
    const ctx: ExecContext = {
      changed: () => this.draw(),
      ask: async (sub, task) => {
        const turns: Turn[] = [{ role: "user", content: task }];
        await run({ turns, agent: sub, stream: (m, sent, last) => this.round(model, sub, m, sent, last), exec: (c, t) => sub.exec(c, t, ctx), changed: () => {} });
        const last = turns.filter((t) => t.role === "assistant").pop();
        return { answer: last?.content || last?.error || "The helper gave no answer.", steps: turns.filter((t) => t.role === "tool").length };
      },
    };
    return ctx;
  }

  /** One tool call as a row; a held edit or command adds its diff or command line and the approve and deny buttons. */
  private toolRow(c: ToolCall, res: Turn | undefined): string {
    const r = this.opts.agent()?.row(c) ?? { verb: c.function.name, arg: "", icon: ICON.pulse };
    const state = !res || (!res.content && !res.pending) ? "running" : res.pending ? "waiting for you" : res.content.startsWith("Error") ? "error" : res.decided === "denied" ? "denied" : [res.note, res.compacted ? "shortened" : ""].filter(Boolean).join(" · ");
    let h = `<div class="tch"><span class="ti">${r.icon}</span><span>${esc(r.verb)}</span><span class="ta">${esc(r.arg)}</span><span class="to${state === "running" || state === "waiting for you" ? " run" : ""}">${esc(state)}</span></div>`;
    const p = res?.pending;
    if (p) {
      const what = p.kind === "edit"
        ? `<div class="cc"><div class="cch"><span>${esc(p.path || "")} · +${p.added ?? 0} −${p.removed ?? 0}</span></div><pre>${diffLines(p.diff || "")}</pre></div>`
        : `<div class="cc"><div class="cch"><span>run in the folder</span></div><pre>$ ${esc(p.command || "")}</pre></div>`;
      h += `<div class="appr">${what}<div class="act"><button type="button" class="btn" data-decide="${esc(p.id)}" data-approve>${p.kind === "edit" ? "Apply the edit" : "Run it"}</button>${p.kind === "run" ? `<button type="button" class="btn q" data-decide="${esc(p.id)}" data-approve data-always>Always allow this command</button>` : ""}<button type="button" class="btn q" data-decide="${esc(p.id)}">Deny</button></div></div>`;
    }
    return h;
  }

  draw(): void {
    const stick = this.msgs.scrollHeight - this.msgs.scrollTop - this.msgs.clientHeight < 40;
    if (!this.turns.length) { this.msgs.innerHTML = this.opts.empty(); return; }
    const out: string[] = [];
    // an answer's tool rounds fold into one "Worked" row above the text, as in the console
    let i = 0;
    while (i < this.turns.length) {
      const t = this.turns[i];
      if (t.role === "user") { out.push(`<div class="cm u"><div class="bb">${esc(t.content)}</div></div>`); i++; continue; }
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
      if (work.length) {
        const open = this.openWork.has(i) || live || !this.opts.book;
        h += `<div class="worked" data-work="${i}"><span class="ti">${ICON.pulse}</span>Worked <em>${work.length} step${work.length === 1 ? "" : "s"}</em><span style="margin-left:auto">${open ? ICON.up : ICON.down}</span></div>`;
        if (open) h += `<div class="tth">${work.join("")}</div>`;
      }
      if (sp.think) h += `<details class="think"${live && !sp.body ? " open" : ""}><summary>Thinking</summary><div>${esc(sp.think)}</div></details>`;
      const caret = live ? '<span class="caret"></span>' : "";
      if (sp.body || live) h += `<div class="bb">${sp.body ? render(sp.body) : ""}${caret && !sp.body ? caret : ""}</div>`;
      if (answer.error) h += `<div class="err-line">${esc(answer.error)}</div>`;
      if (answer.stopped) h += `<div class="st">stopped</div>`;
      const stats = [this.opts.agent() && work.length ? `${work.length} tool call${work.length === 1 ? "" : "s"}` : "", answer.stats || ""].filter(Boolean).join(" · ");
      if (stats && !live) h += `<div class="st">${esc(stats)}</div>`;
      out.push(`<div class="cm a">${h}</div>`);
      i = j;
    }
    this.msgs.innerHTML = out.join("");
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
