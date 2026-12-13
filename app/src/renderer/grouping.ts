// How one answer's turns group on screen: everything the model did before its answer folds under one line, in the
// order it happened (thoughts, tool steps and the short notes it wrote between them), and what the person reads or
// answers stays out: the answer itself, and a step waiting on them. Pure: convo.ts draws what this returns.
import type { ToolCall } from "../shared/api";
import { split } from "./markdown";
import type { Turn } from "./turns";

/** One thing the model did or said, in order. `at` is the index of the turn it came from. */
export type Item =
  | { kind: "thought"; id: string; at: number; text: string; thinking: boolean }
  | { kind: "text"; id: string; at: number; text: string; answer: boolean }
  | { kind: "step"; id: string; at: number; call: ToolCall; res?: Turn; running: boolean; pending: boolean };

/** An opened fold's rows: a note the model wrote, or a run of consecutive steps and thoughts. */
export type Entry = { kind: "note"; id: string; item: Item } | { kind: "run"; id: string; items: Item[] };

export interface Grouped {
  /** What folds, in order, and its rows once opened. */
  fold: Item[];
  entries: Entry[];
  /** What stays below the fold: steps waiting on the person, then the answer (or a text still being written). */
  rest: Item[];
  /** Still going: it streams, or a step waits on the person. */
  live: boolean;
}

/** The items of an answer's turns, `from` being the index of its first turn. `streaming` says the reply is still
 * coming into these turns, so a step without a result runs and the newest thought without words after it thinks. */
export function itemsOf(group: Turn[], from: number, streaming: boolean): Item[] {
  const out: Item[] = [];
  const result = (c: ToolCall) => group.find((y) => y.role === "tool" && y.tool_call_id === c.id);
  group.forEach((x, k) => {
    if (x.role !== "assistant") return;
    const at = from + k, calls = x.tool_calls ?? [];
    const sp = split(x.reasoning || "", x.content || "");
    if (sp.think) out.push({ kind: "thought", id: `t${at}`, at, text: sp.think, thinking: streaming && k === group.length - 1 && !sp.body && !calls.length });
    if (sp.body.trim()) out.push({ kind: "text", id: `x${at}`, at, text: sp.body, answer: !calls.length });
    for (const c of calls) {
      const res = result(c), pending = !!res?.pending && !res.decided;
      out.push({ kind: "step", id: c.id, at, call: c, res, pending, running: streaming && !res?.content && !pending });
    }
  });
  return out;
}

function lastIndex(items: Item[], test: (x: Item) => boolean): number {
  for (let i = items.length - 1; i >= 0; i--) if (test(items[i])) return i;
  return -1;
}

const pending = (x: Item) => x.kind === "step" && x.pending;
const isProcess = (x: Item) => x.kind !== "text";

/** Split an answer's items into the fold and what stays below it. A finished turn folds everything before its answer; a
 * live one folds up to its newest step that is not waiting on the person (a running step folds, and its line says so). */
export function groupItems(items: Item[], streaming: boolean): Grouped {
  const live = streaming || items.some(pending);
  const lastProcess = lastIndex(items, (x) => isProcess(x) && !pending(x));
  let cut = lastProcess + 1;
  if (!live) {
    const answer = lastIndex(items, (x) => x.kind === "text");
    if (answer > lastProcess) cut = answer;
  }
  const folded = items.slice(0, cut);
  const fold = folded.filter((x) => !pending(x));
  return { fold, entries: entriesOf(fold), rest: [...folded.filter(pending), ...items.slice(cut)], live };
}

/** An opened fold reads in order: each note, and between them the runs of steps and thoughts. */
export function entriesOf(fold: Item[]): Entry[] {
  const out: Entry[] = [];
  for (const item of fold) {
    if (item.kind === "text") { out.push({ kind: "note", id: item.id, item }); continue; }
    const last = out[out.length - 1];
    if (last?.kind === "run") last.items.push(item);
    else out.push({ kind: "run", id: item.id, items: [item] });
  }
  return out;
}

/** A fold of nothing but steps lists them, since one run row under the fold's own line would say the same twice. */
export function grouped(entries: Entry[]): boolean {
  return entries.some((e) => e.kind !== "run");
}

/** Whether a run row is open: as the reader left it, else open while it is the newest run of a live turn. */
export function runOpen(g: Grouped, id: string, opened: ReadonlyMap<string, boolean>): boolean {
  return opened.get(id) ?? (g.live && g.entries[g.entries.length - 1]?.id === id);
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** Seconds as the fold says them: at least one. */
export function secsText(s: number): string {
  return `${Math.max(1, Math.round(s))} s`;
}

/** The steps a fold holds: its tool calls and its thoughts, not its notes. */
export function stepCount(fold: Item[]): number {
  return fold.filter(isProcess).length;
}

/** The collapsed fold's line: "Worked for 4 s · 3 steps", or "Thought for 2 s" for a turn that only thought. `took` is
 * the question's seconds (once it ended); `secs` a thought's seconds on screen, 0 when unknown. */
export function foldLabel(fold: Item[], took: number | undefined, secs: (at: number) => number): string {
  const tools = fold.filter((x) => x.kind === "step").length;
  if (!tools) {
    const s = fold.reduce((n, x) => n + (x.kind === "thought" ? secs(x.at) : 0), 0);
    return s ? `Thought for ${secsText(s)}` : "Thought";
  }
  return `Worked${took ? ` for ${secsText(took)}` : ""} · ${plural(stepCount(fold), "step")}`;
}

/** A thought's own row: "Thinking" while it runs, then "Thought for 2 s" ("Thought" when its time is unknown). */
export function thoughtLabel(thinking: boolean, secs: number): string {
  return thinking ? "Thinking" : secs ? `Thought for ${secsText(secs)}` : "Thought";
}

/** What a collapsed run did: "2 tools, 1 thought". */
export function runLabel(items: Item[]): string {
  const tools = items.filter((x) => x.kind === "step").length, thoughts = items.filter((x) => x.kind === "thought").length;
  return [tools ? plural(tools, "tool") : "", thoughts ? plural(thoughts, "thought") : ""].filter(Boolean).join(", ");
}

/** What a running turn is doing now: its newest running step, else a thought it is thinking. */
export function nowItem(fold: Item[]): Item | undefined {
  const i = lastIndex(fold, (x) => x.kind === "step" && x.running);
  if (i >= 0) return fold[i];
  const t = lastIndex(fold, (x) => x.kind === "thought" && x.thinking);
  return t >= 0 ? fold[t] : undefined;
}
