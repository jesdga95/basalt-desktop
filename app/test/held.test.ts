import { describe, expect, it } from "vitest";
import { heldOf, type Turn } from "../src/renderer/turns";

const tool = (extra: Partial<Turn>): Turn => ({ role: "tool", content: "", ...extra });
const call = { id: "c", type: "function" as const, function: { name: "edit", arguments: "{}" } };

describe("held edits and commands", () => {
  it("lists the chat's own and a subagent's, undecided ones only, in order", () => {
    const turns: Turn[] = [
      tool({ pending: { id: "a", kind: "edit" } }),
      tool({ pending: { id: "b", kind: "run", command: "ls" }, decided: "approved" }),
      tool({ steps: [{ call, res: tool({ pending: { id: "c", kind: "edit" } }) }, { call, res: null }, { call, res: tool({ pending: { id: "d", kind: "run" }, decided: "denied" }) }] }),
      tool({ pending: { id: "e", kind: "run" } }),
    ];
    expect(heldOf(turns).map((p) => p.id)).toEqual(["a", "c", "e"]);
  });
});
