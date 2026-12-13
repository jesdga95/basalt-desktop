// How a tool call shows as a row (its verb, its argument, an icon) and how an agent says it asks. Display only: the
// agent runs the calls.
import type { ToolCall } from "../shared/api";
import { ICON } from "./dom";

/** Which agent a conversation talks to: the workspace of a chat's folder, Salty, or none (plain chat). */
export type AgentKind = "work" | "salty" | "none";

/** A folder's approval rules as the agent keeps them. */
export interface Rules { auto_edit: boolean; allow: string[] }
/** The rules of the folders shown so far, by folder id (the files panel reads and changes them). */
export const rules = new Map<string, Rules>();

export interface Row { verb: string; arg: string; icon: string }

export function args(c: ToolCall): Record<string, unknown> {
  try {
    const a = JSON.parse(c.function.arguments || "{}");
    return a && typeof a === "object" ? a : {};
  } catch {
    return {};
  }
}

/** The call's row: a verb and its argument, such as "Read" and "src/app.ts". */
export function rowFor(kind: AgentKind, c: ToolCall): Row {
  const a = args(c);
  const s = (k: string) => String(a[k] ?? "");
  if (kind === "salty") {
    const arg = c.function.name === "search_docs" ? `"${s("query")}"` : c.function.name === "read_doc" ? [a.path, a.section].filter(Boolean).join(" · ") : "";
    const icon = { live_state: ICON.pulse, search_docs: ICON.search, read_doc: ICON.doc }[c.function.name] ?? ICON.pulse;
    return { verb: c.function.name, arg, icon };
  }
  switch (c.function.name) {
    case "read": return { verb: "Read", arg: s("path"), icon: ICON.doc };
    case "search": return { verb: "Searched", arg: `"${s("query")}"${a.path ? ` in ${s("path")}` : ""}`, icon: ICON.search };
    case "list": return { verb: "Listed", arg: s("path") || ".", icon: ICON.folder };
    case "edit": return { verb: a.old ? "Edited" : "Wrote", arg: s("path"), icon: ICON.edit };
    case "run": return { verb: "Ran", arg: s("command"), icon: ICON.run };
    case "task": return { verb: "Asked a helper", arg: s("task"), icon: ICON.search };
    default: return { verb: c.function.name, arg: "", icon: ICON.pulse };
  }
}

/** A word on how the agent asks, shown under the composer. */
export function modeFor(kind: AgentKind, folderId: string | undefined): string {
  if (kind !== "work") return "";
  return folderId && rules.get(folderId)?.auto_edit ? "Edits apply without asking · commands ask" : "Edits and commands ask first";
}
