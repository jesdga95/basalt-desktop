import { describe, expect, it } from "vitest";
import { appliedFiles, mayOpenFiles } from "../src/renderer/autoopen";
import type { Turn } from "../src/renderer/turns";

const result = (id: string, path: string, more: Partial<Turn> = {}): Turn => ({ role: "tool", tool_call_id: id, content: "ok", edit: { path, diff: "", added: 1, removed: 0 }, ...more });

describe("a written file opens in Files", () => {
  it("names the applied steps once, oldest first", () => {
    const seen = new Set<string>();
    const turns: Turn[] = [{ role: "user", content: "draw" }, result("a", "one.svg"), result("b", "two.txt")];
    expect(appliedFiles(turns, 0, seen)).toEqual(["one.svg", "two.txt"]);
    expect(appliedFiles(turns, 0, seen)).toEqual([]);
    expect(appliedFiles([...turns, result("c", "one.svg")], 3, seen)).toEqual(["one.svg"]);
  });

  it("skips a step still waiting, denied or failed", () => {
    const turns: Turn[] = [
      { role: "tool", tool_call_id: "w", content: "", pending: { id: "w", kind: "edit", path: "w.txt" } },
      result("d", "d.txt", { decided: "denied" }),
      { role: "tool", tool_call_id: "f", content: "Error: no such file" },
      result("g", "g.txt", { content: "Error: could not write" }),
    ];
    expect(appliedFiles(turns, 0, new Set())).toEqual([]);
  });

  it("takes the panel only when none is open or Files is", () => {
    expect(mayOpenFiles("chat", null)).toBe(true);
    expect(mayOpenFiles("chat", "files")).toBe(true);
    expect(mayOpenFiles("chat", "changes")).toBe(false);
    expect(mayOpenFiles("chat", "salty")).toBe(false);
    expect(mayOpenFiles("settings", null)).toBe(false);
  });
});
