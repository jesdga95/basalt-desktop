// How a tool call shows as a step: an icon by its kind, a verb and its target. Display only: the agent runs the calls.
import type { ToolCall } from "../shared/api";
import type { IconName } from "./dom";

/** Which agent a conversation talks to: the workspace of a chat's folder, Salty, or none (plain chat). */
export type AgentKind = "work" | "salty" | "none";

/** How edits and commands go: they wait for the user's OK, or they run and git keeps the changes. */
export type Mode = "ask" | "auto";

/** A step's verb (past tense, once done), its target and icon; `doing` is the verb while it runs, `ask` while it waits for
 * the user. */
export interface Row { verb: string; doing: string; arg: string; icon: IconName; ask?: string }

export function args(c: ToolCall): Record<string, unknown> {
  try {
    const a = JSON.parse(c.function.arguments || "{}");
    return a && typeof a === "object" ? a : {};
  } catch {
    return {};
  }
}

/** The call's step: a verb and its target, such as "Read" and "src/app.ts". `folder` is the chat folder's name, which
 * a listing of the folder itself shows instead of ".". */
export function rowFor(kind: AgentKind, c: ToolCall, folder = ""): Row {
  const a = args(c);
  const s = (k: string) => String(a[k] ?? "");
  if (kind === "salty") {
    switch (c.function.name) {
      case "search_docs": return { verb: "Searched the docs for", doing: "Searching the docs for", arg: s("query"), icon: "search" };
      case "read_doc": return { verb: "Read", doing: "Reading", arg: [a.path, a.section].filter(Boolean).join(" · "), icon: "file" };
      default: return { verb: "Read the live state", doing: "Reading the live state", arg: "", icon: "gauge" };
    }
  }
  switch (c.function.name) {
    case "read": return { verb: "Read", doing: "Reading", arg: s("path"), icon: "file" };
    case "search": return { verb: "Searched for", doing: "Searching for", arg: `${s("query")}${a.path ? ` in ${s("path")}` : ""}`, icon: "search" };
    case "list": {
      const rel = s("path").replace(/^(\.\/)+/, "").replace(/\/+$/, "");
      return { verb: "Listed", doing: "Listing", arg: rel && rel !== "." ? rel : folder || "the folder", icon: "folder" };
    }
    case "view_image": return { verb: "Viewed", doing: "Viewing", arg: s("path"), icon: "image" };
    case "write": return { verb: "Wrote", doing: "Writing", ask: "Write", arg: s("path"), icon: "edit" };
    // an edit with no old text is a whole-file write from before write was its own tool
    case "edit": return a.old ? { verb: "Edited", doing: "Editing", ask: "Edit", arg: s("path"), icon: "edit" } : { verb: "Wrote", doing: "Writing", ask: "Write", arg: s("path"), icon: "edit" };
    case "run": return { verb: "Ran", doing: "Running", ask: "Run", arg: s("command"), icon: "run" };
    case "task": return { verb: "Asked a subagent", doing: "Asking a subagent", arg: s("task"), icon: "search" };
    default: return { verb: c.function.name, doing: c.function.name, arg: "", icon: "gauge" };
  }
}
