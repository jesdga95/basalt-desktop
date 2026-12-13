// A file the model writes or edits opens in the Files panel as the step finishes. The decision is kept here, apart from
// the screen: which finished steps are new, and whether the panel may be taken.
import type { Turn } from "./turns";

/** The files of steps that were applied in the turns from `from` on and not seen before, oldest first; marks them seen. */
export function appliedFiles(turns: Turn[], from: number, seen: Set<string>): string[] {
  const out: string[] = [];
  for (let i = Math.max(0, from); i < turns.length; i++) {
    const t = turns[i];
    const id = t.tool_call_id;
    if (t.role !== "tool" || !id || seen.has(id) || !t.edit?.path) continue;
    if (t.decided === "denied" || t.content.startsWith("Error")) continue;
    seen.add(id);
    out.push(t.edit.path);
  }
  return out;
}

/** Whether Files may open by itself: on the chat, and with no panel open or Files already open (Changes and Salty stay). */
export function mayOpenFiles(page: string, shown: string | null): boolean {
  return page === "chat" && (shown === null || shown === "files");
}
