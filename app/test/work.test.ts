import { describe, expect, it } from "vitest";

// the preload's API, before the store reads it
(globalThis as unknown as { basalt: unknown }).basalt = { manager: { request: async () => ({}) } };


const folder = { id: "f_1", name: "site", path: "/code/site" };
const call = (name: string, args: object) => ({ id: "c1", type: "function" as const, function: { name, arguments: JSON.stringify(args) } });

describe("steps and the chat list", async () => {
  const { rowFor } = await import("../src/renderer/rows");
  const { dayGroups, shortName } = await import("../src/renderer/views/chat");
  const { metaLine } = await import("../src/renderer/convo");
  const { diffRows, diffCounts, hs } = await import("../src/renderer/dom");

  it("shows each tool call as an icon, a verb and its target", () => {
    expect(rowFor("work", call("search", { query: "legend", path: "src" }))).toEqual({ verb: "Searched for", doing: "Searching for", arg: "legend in src", icon: "search" });
    expect(rowFor("work", call("edit", { path: "a.ts", old: "x", new: "y" })).verb).toBe("Edited");
    expect(rowFor("work", call("view_image", { path: "pelican.svg" }))).toEqual({ verb: "Viewed", doing: "Viewing", arg: "pelican.svg", icon: "image" });
    expect(rowFor("work", call("write", { path: "a.ts", content: "y" }))).toEqual({ verb: "Wrote", doing: "Writing", ask: "Write", arg: "a.ts", icon: "edit" });
    // chats saved before write was a tool hold whole-file writes as an edit with no old text
    expect(rowFor("work", call("edit", { path: "a.ts", new: "y" })).verb).toBe("Wrote");
    expect(rowFor("work", call("edit", { path: "a.ts", old: "", new: "y" })).ask).toBe("Write");
    expect(rowFor("work", call("run", { command: "cargo test" }))).toEqual({ verb: "Ran", doing: "Running", ask: "Run", arg: "cargo test", icon: "run" });
    expect(rowFor("work", call("edit", { path: "a.ts", old: "x", new: "y" })).ask).toBe("Edit");
    expect(rowFor("work", call("list", {}), "pelican-test").arg).toBe("pelican-test");
    expect(rowFor("work", call("list", { path: "." }), "pelican-test").arg).toBe("pelican-test");
    expect(rowFor("work", call("list", { path: "./src/views/" }), "pelican-test").arg).toBe("src/views");
    expect(rowFor("salty", call("read_doc", { path: "a.md", section: "KV" }))).toEqual({ verb: "Read", doing: "Reading", arg: "a.md · KV", icon: "file" });
  });

  it("groups chats by the day they last changed", () => {
    const now = new Date(2026, 11, 13, 15, 0);
    const at = (d: number, h: number) => new Date(2026, 11, d, h).getTime();
    const g = dayGroups([
      { id: "c_1", title: "now", folder: null, updated: at(13, 9) },
      { id: "c_2", title: "last night", folder, updated: at(12, 23) },
      { id: "c_3", title: "old", folder: null, updated: at(1, 10) },
      { id: "c_4", title: "older", folder: null, updated: at(1, 9) },
    ], now);
    expect(g.map((x) => [x.label, x.chats.map((c) => c.title)])).toEqual([["Today", ["now"]], ["Yesterday", ["last night"]], ["Earlier", ["old", "older"]]]);
    expect(dayGroups([], now)).toEqual([]);
  });

  it("names the model the way the composer says it", () => {
    expect(shortName("Qwen4 35B A3B")).toBe("Qwen4");
    expect(shortName("qwen4-35b-a3b")).toBe("qwen4");
  });

  it("writes the meta line: speed first, then what went with the answer, without the token count", () => {
    expect(metaLine("431 tok/s · 0.14 s to first token · 120 tokens", ["7 tool calls"])).toBe("<b>431 tok/s</b> · 0.14 s to first token · 7 tool calls");
    expect(metaLine("", ["1 image"])).toBe("1 image");
  });

  it("draws a diff without its file headers, and counts its lines", () => {
    const d = "--- a/g.txt\n+++ b/g.txt\n@@ -1 +1 @@\n-Hello\n+Hi\n";
    expect(diffRows(d)).toBe('<div class="h">@@ -1 +1 @@</div><div class="d">-Hello</div><div class="a">+Hi</div>');
    expect(diffCounts(d)).toEqual([1, 1]);
  });

  it("marks status with a labelled hexagon", () => {
    expect(hs("ready")).toContain('class="hs ready"');
    expect(hs("starting")).toContain('aria-label="Starting"');
    expect(hs("offline", "Not reachable")).toContain("<title>Not reachable</title>");
  });
});

describe("context", async () => {
  const { usedTokens } = await import("../src/renderer/turns");
  it("counts what the server counted at the last round", () => {
    expect(usedTokens([{ role: "user", content: "q" }, { role: "assistant", content: "", usage: { prompt: 6000, completion: 500 } }])).toBe(6500);
    expect(usedTokens([{ role: "user", content: "hi" }])).toBe(0);
  });
});

describe("engine versions", async () => {
  const { newer, switchWords } = await import("../src/renderer/views/engine");
  it("orders versions by their numbers", () => {
    expect(["v0.7.3", "v0.10.0", "v0.7.10", "v0.6.2"].sort((a, b) => newer(b, a))).toEqual(["v0.10.0", "v0.7.10", "v0.7.3", "v0.6.2"]);
  });
  it("says what a switch will do in one row", () => {
    expect(switchWords("v0.7.4", false, true, null).ask).toBe("Switch to v0.7.4? It will download it, restart the engine on it, go back by itself if it fails to start.");
    expect(switchWords("v0.7.2", true, false, { kind: "reads" }).ask).toBe("Switch to v0.7.2? It will go back by itself if it fails to start.");
    expect(switchWords("v0.8.0", true, false, { kind: "migrate", from: 2, to: 3 }).ask).toContain("from v2 to v3, and the current file is kept");
    const old = switchWords("v0.6.0", true, true, { kind: "unreadable", keys: ["models.0.kv"] });
    expect(old).toEqual({ ask: "v0.6.0 cannot read models.0.kv in your config. Keep a copy without them for v0.6.0? Your config stays as it is.", copy: true });
  });
});

describe("attachments", async () => {
  const { readAttachment } = await import("../src/renderer/convo");
  it("reads text and images, and refuses what cannot go", async () => {
    expect(await readAttachment(new File(["hello"], "n.txt", { type: "text/plain" }), true)).toEqual({ name: "n.txt", size: 5, text: "hello" });
    const img = await readAttachment(new File([new Uint8Array([1, 2, 3])], "s.png", { type: "image/png" }), true);
    expect(img.image).toBe("data:image/png;base64,AQID");
    await expect(readAttachment(new File([new Uint8Array([1])], "s.png", { type: "image/png" }), false)).rejects.toThrow(/does not read images/);
    await expect(readAttachment(new File([new Uint8Array([0, 1, 2])], "b.bin"), true)).rejects.toThrow(/not a text file/);
  });
});

describe("storage and caches", async () => {
  const { limitWords, cacheUse, folders } = await import("../src/renderer/views/settings");
  it("groups each model's conversation folder under its cache folder", () => {
    const d = (path: string) => ({ path, bytes: 0, files: 0 });
    expect(folders([d("/h/.cache/basalt/a1/conversations"), d("/h/.cache/basalt/b2/conversations"), d("/srv/conv")]).map(([k, n]) => [k, n])).toEqual([["/h/.cache/basalt", 2], ["/srv/conv", 1]]);
  });
  const { applyEngine, engineSetting } = await import("../src/renderer/entry");
  it("says a limit in words", () => {
    expect(limitWords(undefined)).toBe("off");
    expect(limitWords(0)).toBe("off");
    expect(limitWords(8192)).toBe("8192 MiB (8.6 GB)");
  });
  it("reads the engine's cache figures", () => {
    expect(cacheUse(undefined)).toEqual({ ram: "", disk: "" });
    expect(cacheUse({ parked: 2, bytes: 3e9, evictions: 1, disk_files: 4, disk_bytes: 2e9 })).toEqual({ ram: "3.0 GB in use, 2 conversations parked, 1 evicted", disk: "2.0 GB for this model, 4 conversations" });
  });
  it("writes limits into the engine block and finds entries that set their own", () => {
    const text = '{"version": 2, "models": [{"alias": "q", "model": "q.basalt", "conversation-cache-mib": 1024}]}';
    const next = applyEngine(text, { "conversation-cache-mib": 8192, "conversation-cache-disk-mib": null });
    expect(JSON.parse(next).engine).toEqual({ "conversation-cache-mib": 8192 });
    expect(engineSetting(next, "conversation-cache-mib")).toEqual({ value: 8192, own: [{ alias: "q", value: 1024 }] });
    expect(JSON.parse(applyEngine(next, { "conversation-cache-mib": null })).engine).toBeUndefined();
  });
});

describe("a model on its way", async () => {
  const { modelComing, S } = await import("../src/renderer/store");
  it("is reported while the engine starts or loads, and not once loaded", () => {
    S.server = { state: "starting" }; S.frame = null;
    expect(modelComing()).toEqual({ name: "", percent: null });
    S.server = { state: "running" }; S.frame = { engine: { model: "qwen4" }, live: { state: "loading", load: { percent: 42 } } };
    expect(modelComing()).toEqual({ name: "qwen4", percent: 42 });
    S.frame = { engine: { model: "qwen4" }, live: { state: "idle" }, models: [{ id: "qwen4", status: { value: "loaded" } }] };
    expect(modelComing()).toBeNull();
    S.server = { state: "stopped" }; S.frame = null;
    expect(modelComing()).toBeNull();
  });
});
