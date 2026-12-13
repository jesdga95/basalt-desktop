import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { ChatStore } from "../src/main/chats";

let dir = "";
afterEach(() => rmSync(dir, { recursive: true, force: true }));

describe("chat store", () => {
  it("keeps chats across restarts, newest first, and removes them", async () => {
    dir = mkdtempSync(path.join(tmpdir(), "basalt-chats-"));
    const s = new ChatStore(dir);
    const folder = { machine: "m_1", id: "f_1", name: "site", path: "/code/site" };
    const a = s.put({ title: "first", folder: null, turns: [{ role: "user", content: "hi" }] });
    await new Promise((r) => setTimeout(r, 5));
    const b = s.put({ title: "second", folder, turns: [] });
    const again = new ChatStore(dir);
    expect(again.list().map((c) => c.title)).toEqual(["second", "first"]);
    expect(again.get(a.id).turns).toEqual([{ role: "user", content: "hi" }]);
    expect(again.get(b.id).folder).toEqual(folder);
    s.put({ ...again.get(a.id), title: "first, renamed" });
    expect(again.list()[0]!.title).toBe("first, renamed");
    again.remove(b.id);
    expect(again.list()).toHaveLength(1);
    expect(() => again.get("../machines")).toThrow(/not a chat id/);
  });
});
