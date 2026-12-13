// The workspace agent: a chat in a folder gets read, search, list, edit and run, served by the Manager of the machine
// the folder is on, whichever machine runs the model. Edits and commands come back held; the user's approval in the
// chat decides them.
import type { ChatFolder, ToolCall } from "../shared/api";
import { toolArgs, type Agent, type ExecContext, type Turn } from "./agent";
import { ICON } from "./dom";
import { reqOn, S } from "./store";

const TOOLS = [
  { type: "function", function: { name: "read", description: "Read a text file in the folder. Lines come numbered; read long files in parts.", parameters: { type: "object", properties: { path: { type: "string", description: "Path relative to the folder" }, from: { type: "integer", description: "First line, from 1" }, limit: { type: "integer", description: "How many lines" } }, required: ["path"] } } },
  { type: "function", function: { name: "search", description: "Find lines containing some text (case-insensitive) in the folder's files.", parameters: { type: "object", properties: { query: { type: "string" }, path: { type: "string", description: "A subfolder or file to search in; the whole folder when left out" } }, required: ["query"] } } },
  { type: "function", function: { name: "list", description: "List files and subfolders.", parameters: { type: "object", properties: { path: { type: "string", description: "A subfolder; the folder itself when left out" }, depth: { type: "integer", description: "Levels to go down, default 2" } } } } },
  { type: "function", function: { name: "edit", description: "Change a file: replace one exact piece of text (it must occur once) with new text. With old left empty, write the whole file (a new one, or all of an existing one). The user sees the diff and approves it first.", parameters: { type: "object", properties: { path: { type: "string" }, old: { type: "string", description: "The exact text to replace, with enough around it to be unique" }, new: { type: "string" } }, required: ["path", "new"] } } },
  { type: "function", function: { name: "task", description: "Hand a self-contained question to a helper that can list, search and read the folder (not change it) and get its findings back. Use it for wide searches, so your own context stays small.", parameters: { type: "object", properties: { task: { type: "string", description: "What to find out, with everything the helper needs to know" } }, required: ["task"] } } },
  { type: "function", function: { name: "run", description: "Run a shell command in the folder, such as a build or the tests. The user approves it first. Output is cut to the start and the end when long.", parameters: { type: "object", properties: { command: { type: "string" } }, required: ["command"] } } },
];

export const WORK_MAX_ROUNDS = 24;
const LAST_ROUND = "Tool budget used up. Tell the user what you did, what is left, and stop calling tools.";

export function workPrompt(f: ChatFolder, machine: string): string {
  return [
    "You are a coding assistant working in a folder on the user's computer, inside Basalt Desktop.",
    `The folder is ${f.path} on ${machine}. Every path you give is relative to it.`,
    "Look before you change: list, search and read the files you need. Make small, exact edits. Run the build or tests when they exist to check your change.",
    "Reads, searches and helper tasks you call together run at the same time. For a wide question, hand separate parts to several helpers with task in one turn.",
    "Edits and commands wait for the user's approval. If the user denies one, do not retry it the same way; ask what they want instead.",
    "When you are done, say briefly what you changed and why.",
  ].join("\n\n");
}

/** A folder's approval rules as its Manager keeps them. */
export interface Rules { auto_edit: boolean; allow: string[] }
/** The rules of the folders shown so far, by folder id (the files panel reads and changes them). */
export const rules = new Map<string, Rules>();

interface Decision { yes: boolean; always: boolean }
// Held actions waiting for a click, by action id.
const waiting = new Map<string, (d: Decision) => void>();

/** The user's decision on a held action: approve or deny, and for a command whether to allow it from now on. */
export function decideAction(id: string, yes: boolean, always = false): void {
  waiting.get(id)?.({ yes, always });
}

/** Deny everything still waiting, when the user stops the turn. */
export function denyAll(): void {
  [...waiting.values()].forEach((f) => f({ yes: false, always: false }));
}

type Pending = NonNullable<Turn["pending"]>;
interface ToolAnswer { result?: Record<string, unknown>; pending?: Pending }

/** A tool's result as the model reads it, and the short note on its row. */
export function describe(name: string, r: Record<string, unknown>): { text: string; note: string } {
  const n = (k: string) => Number(r[k] ?? 0);
  if (name === "read") {
    const last = n("from") + n("lines") - 1;
    return { text: `${r.path} lines ${n("from")}-${last} of ${n("total")}\n${r.text}`, note: `${n("lines")} lines` };
  }
  if (name === "search") {
    const hits = (r.hits as { path: string; line: number; text: string }[]) || [];
    return { text: hits.length ? hits.map((h) => `${h.path}:${h.line}: ${h.text}`).join("\n") : "No matches.", note: `${hits.length} hit${hits.length === 1 ? "" : "s"}` };
  }
  if (name === "list") {
    const e = (r.entries as { path: string; dir: boolean }[]) || [];
    return { text: e.map((x) => (x.dir ? `${x.path}/` : x.path)).join("\n") || "Empty.", note: `${e.length} entries` };
  }
  if (name === "edit") return { text: `Edited ${r.path} (+${n("added")} -${n("removed")}).`, note: `+${n("added")} −${n("removed")} · ${r.auto ? "applied" : "approved"}` };
  if (name === "run") {
    const exit = r.exit == null ? (r.timed_out ? "stopped at the time limit" : "ended by a signal") : `exit ${r.exit}`;
    return { text: `${exit} after ${n("seconds").toFixed(1)} s\n${r.output}`, note: `${exit} · ${n("seconds").toFixed(1)} s${r.auto ? " · allowed" : ""}` };
  }
  return { text: JSON.stringify(r), note: "" };
}

const READ_TOOLS = new Set(["read", "search", "list"]);
const HELPER_ROUNDS = 12;

/** The helper the task tool starts: the folder's read-only tools and a prompt to report findings. */
export function helperAgent(f: ChatFolder): Agent {
  const main = workAgent(f);
  return {
    ...main,
    name: "The helper",
    prompt: [`You help a coding assistant by looking things up in the folder ${f.path}. Every path is relative to it.`,
      "You can list, search and read files, not change them. Answer with what you found: the files and lines that matter, and short quotes. Be brief."].join("\n\n"),
    tools: TOOLS.filter((t) => READ_TOOLS.has(t.function.name)),
    maxRounds: HELPER_ROUNDS,
    exec: (c, t, ctx) => (READ_TOOLS.has(c.function.name) ? main.exec(c, t, ctx) : Promise.resolve(`Error: the helper can only list, search and read`)),
  };
}

export function workAgent(f: ChatFolder): Agent {
  const base = `/m/v1/folders/${encodeURIComponent(f.id)}`;
  return {
    name: "The assistant",
    prompt: workPrompt(f, S.machines.find((m) => m.id === f.machine)?.name || "this machine"),
    tools: TOOLS,
    maxRounds: WORK_MAX_ROUNDS,
    lastRound: LAST_ROUND,
    parallel: (c) => READ_TOOLS.has(c.function.name) || c.function.name === "task",
    mode: rules.get(f.id)?.auto_edit ? "Edits apply without asking · commands ask" : "Edits and commands ask first",
    async exec(c: ToolCall, t: Turn, ctx: ExecContext): Promise<string> {
      const a = toolArgs(c);
      if (a == null) return "Error: the arguments are not valid JSON.";
      const name = c.function.name;
      if (name === "task") {
        const r = await ctx.ask(helperAgent(f), String(a.task ?? ""));
        t.note = `${r.steps} step${r.steps === 1 ? "" : "s"}`;
        return r.answer;
      }
      const r = await reqOn<ToolAnswer>(f.machine, "POST", `${base}/tools/${encodeURIComponent(name)}`, a);
      let result = r.result;
      if (r.pending) {
        t.pending = r.pending;
        ctx.changed();
        const { yes, always } = await new Promise<Decision>((resolve) => waiting.set(r.pending!.id, resolve));
        waiting.delete(r.pending.id);
        t.pending = undefined;
        t.decided = yes ? "approved" : "denied";
        ctx.changed();
        const d = await reqOn<{ result: Record<string, unknown> }>(f.machine, "POST", `${base}/actions/${encodeURIComponent(r.pending.id)}`, { approve: yes, always });
        if (always) rules.set(f.id, { ...(rules.get(f.id) ?? { auto_edit: false, allow: [] }), allow: [...(rules.get(f.id)?.allow ?? []), r.pending.command ?? ""] });
        if (!yes) return `The user denied this ${name === "edit" ? "edit" : "command"}.`;
        result = d.result;
      }
      const out = describe(name, result || {});
      t.note = out.note;
      return out.text;
    },
    row(c: ToolCall) {
      const a = toolArgs(c) || {};
      const s = (k: string) => String(a[k] ?? "");
      switch (c.function.name) {
        case "read": return { verb: "Read", arg: s("path"), icon: ICON.doc };
        case "search": return { verb: "Searched", arg: `"${s("query")}"${a.path ? ` in ${s("path")}` : ""}`, icon: ICON.search };
        case "list": return { verb: "Listed", arg: s("path") || ".", icon: ICON.folder };
        case "edit": return { verb: a.old ? "Edited" : "Wrote", arg: s("path"), icon: ICON.edit };
        case "run": return { verb: "Ran", arg: s("command"), icon: ICON.run };
        case "task": return { verb: "Asked a helper", arg: s("task"), icon: ICON.search };
        default: return { verb: c.function.name, arg: "", icon: ICON.pulse };
      }
    },
  };
}
