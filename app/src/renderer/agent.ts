// The tool loop both agents share: the conversation as the model gets it, streamed tool-call deltas, and rounds of
// calls and results until the model answers. Salty (salty.ts) and the folder workspace (work.ts) are its agents.
import type { ChatMessage, ContentPart, SentMessage, ToolCall } from "../shared/api";
import type { DocHit } from "./salty";

/** What a running call can ask of the conversation it runs in. */
export interface ExecContext {
  /** Redraw, after the agent annotated the tool turn. */
  changed(): void;
  /** Run `agent` on its own conversation about `task`, on the same model, and answer its final reply. */
  ask(agent: Agent, task: string): Promise<{ answer: string; steps: number }>;
}

/** An assistant with tools: its system prompt, tool definitions, round budget, and how it runs and shows a call. */
export interface Agent {
  name: string;
  prompt: string;
  tools: object[];
  maxRounds: number;
  /** Sent as the last round's system message, when the budget is used up. */
  lastRound: string;
  /** Runs a call. `t` is its tool turn, already shown. */
  exec(c: ToolCall, t: Turn, ctx: ExecContext): Promise<string>;
  /** A word on how it asks, shown under the composer, such as "Edits ask first". */
  mode?: string;
  /** Whether a call may run at the same time as its neighbours (reads and helpers; never edits or commands). */
  parallel?: (c: ToolCall) => boolean;
  /** The call's row: a verb and its argument, such as "Read" and "src/app.ts". */
  row(c: ToolCall): { verb: string; arg: string; icon: string };
}

/** A turn as the drawer keeps it: assistant turns carry their reasoning, tool calls and stats beside the OpenAI fields. */
export interface Turn extends ChatMessage {
  reasoning?: string;
  error?: string;
  stopped?: boolean;
  stats?: string;
  /** Book mode: the docs sections found for the question, shown as a list instead of text. */
  hits?: DocHit[];
  query?: string;
  /** Drawn on its own, not folded into the answer before it: book-mode lists and opened docs sections. */
  alone?: boolean;
  /** A tool turn's short outcome for its row, such as "6 hits" or "exit 0 · 4.2 s". */
  note?: string;
  /** A tool turn waiting for the user: the edit (with its diff) or the command, until approved or denied. */
  pending?: { id: string; kind: "edit" | "run"; path?: string; diff?: string; added?: number; removed?: number; command?: string };
  /** What the user decided on a held action, shown on its row. */
  decided?: "approved" | "denied";
  /** The server's token counts for the round that wrote this turn: the prompt it read and what it wrote. */
  usage?: { prompt: number; completion: number };
  /** A tool result shortened by compaction. */
  compacted?: boolean;
  /** The first reply's speed, drawn large above it: tokens a second, seconds to the first token, tokens written. */
  speed?: { tps: number; ttft: number; n: number; done?: boolean };
  /** Files the user attached to a question: a text file's contents, or an image as a data URL. */
  files?: Attachment[];
}

export interface Attachment { name: string; size: number; text?: string; image?: string }

/** A question as sent: its text files follow it in fenced blocks, and its images go as image parts. */
export function userContent(t: Turn): string | ContentPart[] {
  const texts = (t.files || []).filter((f) => f.text != null).map((f) => `\n\n${f.name}:\n\`\`\`\n${f.text}\n\`\`\``).join("");
  const text = t.content + texts;
  const images = (t.files || []).filter((f) => f.image);
  if (!images.length) return text;
  return [{ type: "text", text }, ...images.map((f): ContentPart => ({ type: "image_url", image_url: { url: f.image as string } }))];
}

/** The conversation as sent: the system prompt, then every turn; a call without all its results goes as plain text. */
export function messages(turns: Turn[], agent: Agent | null): SentMessage[] {
  const out: SentMessage[] = agent ? [{ role: "system", content: agent.prompt }] : [];
  let allowed: Set<string> | null = null;
  turns.forEach((m, i) => {
    if (m.role === "user") { allowed = null; out.push({ role: "user", content: userContent(m) }); return; }
    if (m.role === "assistant") {
      const calls = m.tool_calls || [];
      const got = new Set<string>();
      for (let j = i + 1; j < turns.length && turns[j].role === "tool"; j++) got.add(turns[j].tool_call_id || "");
      if (agent && calls.length && calls.every((c) => got.has(c.id))) {
        out.push({ role: "assistant", content: m.content || "", tool_calls: calls.map((c) => ({ id: c.id, type: "function", function: { ...c.function } })) });
        allowed = new Set(calls.map((c) => c.id));
      } else {
        allowed = null;
        if (!(calls.length && !m.content)) out.push({ role: "assistant", content: m.content || "" });
      }
      return;
    }
    if (m.role === "tool" && agent && allowed?.has(m.tool_call_id || "")) {
      out.push({ role: "tool", tool_call_id: m.tool_call_id, content: m.content });
      allowed.delete(m.tool_call_id || "");
    }
  });
  return out;
}

interface CallDelta { index?: number; id?: string; function?: { name?: string; arguments?: string } }

/** Streamed tool calls arrive in pieces keyed by index: the id and name once, the arguments in fragments. */
export function toolDeltas(acc: ToolCall[], parts: CallDelta[] | undefined): ToolCall[] {
  for (const p of parts || []) {
    const i = Number.isInteger(p.index) ? (p.index as number) : 0;
    const e = acc[i] || (acc[i] = { id: "", type: "function", function: { name: "", arguments: "" } });
    if (p.id) e.id = p.id;
    if (p.function?.name && !e.function.name) e.function.name = p.function.name;
    if (p.function?.arguments) e.function.arguments += p.function.arguments;
  }
  return acc;
}

export const calls = (acc: ToolCall[]): ToolCall[] => acc.filter(Boolean).map((c, i) => ({ ...c, id: c.id || `call_${i}` }));

export function toolArgs(c: ToolCall): Record<string, unknown> | null {
  try {
    const a = JSON.parse(c.function.arguments || "{}");
    return a && typeof a === "object" ? a : {};
  } catch {
    return null;
  }
}

/** What one streamed round returned. */
export interface Round { finish: string; calls: ToolCall[] }

/** The tool loop: stream a round; while it ends in tool calls, run them and ask again, at most the agent's rounds. */
export async function run(opts: {
  turns: Turn[];
  agent: Agent | null;
  stream: (m: Turn, sent: SentMessage[], last: boolean) => Promise<Round>;
  /** Runs one call; `t` is its tool turn, already shown, for the agent to annotate. */
  exec: (c: ToolCall, t: Turn) => Promise<string>;
  /** Called before every round, so the owner can compact the turns when the context fills. */
  prepare?: () => void;
  changed: () => void;
}): Promise<"done" | "stopped" | "capped"> {
  const { turns, agent } = opts;
  for (let round = 0; ; round++) {
    opts.prepare?.();
    const m: Turn = { role: "assistant", content: "", reasoning: "" };
    turns.push(m);
    // the reply's place shows at once, before its first token
    opts.changed();
    const last = !!agent && round >= agent.maxRounds;
    const sent = messages(turns.slice(0, -1), agent);
    if (agent && last) sent.push({ role: "system", content: agent.lastRound });
    let res: Round;
    try {
      res = await opts.stream(m, sent, last);
    } catch (e) {
      if ((e as Error).name === "AbortError") m.stopped = true;
      else m.error = (e as Error).message || String(e);
      return "stopped";
    }
    const cs = agent && res.finish === "tool_calls" ? res.calls : [];
    if (!cs.length) return "done";
    if (last) { m.error = `${agent?.name} kept calling tools after the budget ran out.`; return "capped"; }
    m.tool_calls = cs;
    // neighbouring calls the agent marks parallel run together; the rest one at a time, in order
    for (let i = 0; i < cs.length;) {
      let j = i + 1;
      if (agent?.parallel?.(cs[i])) while (j < cs.length && agent.parallel(cs[j])) j++;
      const batch = cs.slice(i, j).map((c) => ({ c, t: { role: "tool", tool_call_id: c.id, content: "" } as Turn }));
      turns.push(...batch.map((b) => b.t));
      opts.changed();
      await Promise.all(batch.map(async ({ c, t }) => {
        try { t.content = await opts.exec(c, t); } catch (e) { t.content = `Error: ${(e as Error).message || e}`; }
        opts.changed();
      }));
      i = j;
    }
  }
}

/** The context the conversation used at its last round, as the server counted it (0 before any round). */
export function usedTokens(turns: Turn[]): number {
  for (let i = turns.length - 1; i >= 0; i--) {
    const u = turns[i].usage;
    if (u) return u.prompt + u.completion;
  }
  return 0;
}

export const COMPACT_AT = 0.7;
const KEEP_CHARS = 300;

/**
 * Shorten long tool results from before the latest question, once, when the last round used more than COMPACT_AT of
 * the context. Everything after the cut point is sent as before, so the server's cache holds from the next round on.
 * Answers how many results were shortened.
 */
export function compact(turns: Turn[], maxContext: number): number {
  if (!maxContext || usedTokens(turns) < COMPACT_AT * maxContext) return 0;
  let lastUser = -1;
  turns.forEach((t, i) => { if (t.role === "user") lastUser = i; });
  let n = 0;
  for (let i = 0; i < lastUser; i++) {
    const t = turns[i];
    if (t.role !== "tool" || t.compacted || t.content.length <= KEEP_CHARS * 2) continue;
    t.content = `${t.content.slice(0, KEEP_CHARS)}\n[shortened to save context; call the tool again for the rest]`;
    t.compacted = true;
    n++;
  }
  return n;
}
