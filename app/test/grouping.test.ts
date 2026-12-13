import { describe, expect, it } from "vitest";
import { entriesOf, foldLabel, groupItems, grouped, itemsOf, nowItem, runLabel, runOpen, thoughtLabel } from "../src/renderer/grouping";
import type { Turn } from "../src/renderer/turns";

const call = (id: string, name: string, args: object = {}) => ({ id, type: "function" as const, function: { name, arguments: JSON.stringify(args) } });
const ai = (reasoning: string, content: string, calls: string[] = []): Turn =>
  ({ role: "assistant", reasoning, content, ...(calls.length ? { tool_calls: calls.map((id) => call(id, "read", { path: `${id}.txt` })) } : {}) });
const tool = (id: string, content = "ok", extra: Partial<Turn> = {}): Turn => ({ role: "tool", tool_call_id: id, content, ...extra });
const kinds = (xs: { kind: string; id: string }[]) => xs.map((x) => `${x.kind}:${x.id}`);
const noSecs = () => 0;

// a finished turn: a thought, a tool, a note with a tool, then a thought and the answer
const mixed: Turn[] = [ai("Let me look.", "", ["a"]), tool("a"), ai("", "greet.txt says Hello. Now the list.", ["b"]), tool("b"), ai("All read.", "Done.")];

describe("one fold per answer", () => {
  it("keeps what the model did in the order it happened", () => {
    expect(kinds(itemsOf(mixed, 4, false))).toEqual(["thought:t4", "step:a", "text:x6", "step:b", "thought:t8", "text:x8"]);
  });

  it("folds everything before the answer of a finished turn, and leaves the answer out", () => {
    const g = groupItems(itemsOf(mixed, 4, false), false);
    expect(g.live).toBe(false);
    expect(kinds(g.fold)).toEqual(["thought:t4", "step:a", "text:x6", "step:b", "thought:t8"]);
    expect(kinds(g.rest)).toEqual(["text:x8"]);
    expect(kinds(g.entries)).toEqual(["run:t4", "note:x6", "run:b"]);
    expect(grouped(g.entries)).toBe(true);
    expect(foldLabel(g.fold, 4.2, noSecs)).toBe("Worked for 4 s · 4 steps");
  });

  it("cuts a live turn after its newest step, so the text still being written stays out", () => {
    const turns = [ai("Let me look.", "", ["a"]), tool("a"), ai("Read it.", "Hel")];
    const g = groupItems(itemsOf(turns, 0, true), true);
    expect(g.live).toBe(true);
    expect(kinds(g.fold)).toEqual(["thought:t0", "step:a", "thought:t2"]);
    expect(kinds(g.rest)).toEqual(["text:x2"]);
    expect(nowItem(g.fold)).toBeUndefined();
  });

  it("folds a note between tool calls once the next step comes, not before", () => {
    const writing = groupItems(itemsOf([ai("", "", ["a"]), tool("a"), ai("", "Now the list.")], 0, true), true);
    expect(kinds(writing.rest)).toEqual(["text:x2"]);
    const called = groupItems(itemsOf([ai("", "", ["a"]), tool("a"), ai("", "Now the list.", ["b"])], 0, true), true);
    expect(kinds(called.fold)).toEqual(["step:a", "text:x2", "step:b"]);
    expect(called.rest).toEqual([]);
  });

  it("says what a live turn does now: its newest running step, else the thought it is thinking", () => {
    const running = itemsOf([ai("Plan.", "", ["a", "b"]), tool("a")], 0, true);
    expect(nowItem(groupItems(running, true).fold)?.id).toBe("b");
    const thinking = itemsOf([ai("Plan.", "", ["a"]), tool("a"), ai("Hmm", "")], 0, true);
    const now = nowItem(groupItems(thinking, true).fold);
    expect(now?.kind === "thought" && now.thinking).toBe(true);
    expect(now?.id).toBe("t2");
    // a turn that is not streaming runs nothing
    expect(nowItem(groupItems(itemsOf([ai("", "", ["a"])], 0, false), false).fold)).toBeUndefined();
  });

  it("keeps a step waiting on the person out of the fold, under it", () => {
    const held = tool("b", "", { pending: { id: "p1", kind: "edit", path: "b.txt" } });
    const g = groupItems(itemsOf([ai("Look.", "", ["a"]), tool("a"), ai("Change it.", "", ["b"]), held], 0, false), false);
    expect(g.live).toBe(true);
    expect(kinds(g.fold)).toEqual(["thought:t0", "step:a", "thought:t2"]);
    expect(kinds(g.rest)).toEqual(["step:b"]);
    expect(foldLabel(g.fold, undefined, noSecs)).toBe("Worked · 3 steps");
    // once decided it is a step like the others
    const done = groupItems(itemsOf([ai("Look.", "", ["a"]), tool("a"), ai("Change it.", "", ["b"]), tool("b", "ok", { decided: "approved" })], 0, false), false);
    expect(kinds(done.fold)).toEqual(["thought:t0", "step:a", "thought:t2", "step:b"]);
  });

  it("reads a turn that only thought as Thought for N s", () => {
    const g = groupItems(itemsOf([ai("Easy.", "Hello.")], 2, false), false);
    expect(kinds(g.fold)).toEqual(["thought:t2"]);
    expect(kinds(g.rest)).toEqual(["text:x2"]);
    expect(foldLabel(g.fold, 3, (at) => (at === 2 ? 2.4 : 0))).toBe("Thought for 2 s");
    expect(foldLabel(g.fold, 3, noSecs)).toBe("Thought");
    // a thought in <think> tags is one too
    expect(kinds(itemsOf([ai("", "<think>Easy.</think>Hello.")], 0, false))).toEqual(["thought:t0", "text:x0"]);
  });

  it("counts thoughts as steps, and names a run by what it holds", () => {
    const g = groupItems(itemsOf([ai("Look.", "", ["a", "b"]), tool("a"), tool("b"), ai("", "Done.")], 0, false), false);
    expect(foldLabel(g.fold, 0.4, noSecs)).toBe("Worked for 1 s · 3 steps");
    expect(runLabel(g.fold)).toBe("2 tools, 1 thought");
    // nothing but steps: listed directly, without a run row
    expect(grouped(g.entries)).toBe(false);
    expect(thoughtLabel(true, 0)).toBe("Thinking");
    expect(thoughtLabel(false, 1.6)).toBe("Thought for 2 s");
  });

  it("keeps the newest run of a live turn open, and each run as the reader left it", () => {
    const g = groupItems(itemsOf([ai("", "", ["a"]), tool("a"), ai("", "Next.", ["b", "c"]), tool("b")], 0, true), true);
    expect(kinds(g.entries)).toEqual(["run:a", "note:x2", "run:b"]);
    expect(runOpen(g, "b", new Map())).toBe(true);
    expect(runOpen(g, "a", new Map())).toBe(false);
    expect(runOpen(g, "b", new Map([["b", false]]))).toBe(false);
    expect(runOpen({ ...g, live: false }, "b", new Map())).toBe(false);
  });

  it("leaves an empty note out", () => {
    expect(kinds(entriesOf(itemsOf([ai("", "  ", ["a"]), tool("a")], 0, false)))).toEqual(["run:a"]);
  });
});
