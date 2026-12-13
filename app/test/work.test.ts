import { describe, expect, it } from "vitest";
import type { ExecContext, Turn } from "../src/renderer/agent";

const calls: { method: string; path: string; body?: unknown; machine?: string }[] = [];
let answer: (path: string, body?: unknown) => unknown = () => ({});
// the preload's API, before the store reads it
(globalThis as unknown as { basalt: unknown }).basalt = {
  manager: { request: async (method: string, path: string, body?: unknown, machine?: string) => { calls.push({ method, path, body, machine }); return answer(path, body); } },
};

const folder = { machine: "m_1", id: "f_1", name: "site", path: "/code/site" };
const call = (name: string, args: object) => ({ id: "c1", type: "function" as const, function: { name, arguments: JSON.stringify(args) } });

const ctx = (changed: () => void = () => {}, ask: ExecContext["ask"] = async () => ({ answer: "", steps: 0 })): ExecContext => ({ changed, ask });

describe("workspace agent", async () => {
  const { S } = await import("../src/renderer/store");
  const { decideAction, describe: describeResult, denyAll, helperAgent, workAgent } = await import("../src/renderer/work");
  const { groups } = await import("../src/renderer/views/chat");
  const { changeMark } = await import("../src/renderer/views/workpanel");
  S.machine = { id: "m_1", name: "forge", kind: "local", host: "127.0.0.1", port: 7443, fingerprint: "" } as never;
  S.machines = [S.machine as never];

  it("waits for approval, then sends the decision and reports the result", async () => {
    calls.length = 0;
    answer = (path) => path.endsWith("/tools/edit")
      ? { pending: { id: "a_1", kind: "edit", path: "src/a.ts", diff: "-x\n+y", added: 1, removed: 1 } }
      : { result: { path: "src/a.ts", added: 1, removed: 1 } };
    const t: Turn = { role: "tool", tool_call_id: "c1", content: "" };
    let redraws = 0;
    const done = workAgent(folder).exec(call("edit", { path: "src/a.ts", old: "x", new: "y" }), t, ctx(() => redraws++));
    await new Promise((r) => setTimeout(r, 0));
    expect(t.pending?.id).toBe("a_1");
    decideAction("a_1", true);
    expect(await done).toBe("Edited src/a.ts (+1 -1).");
    expect(t.pending).toBeUndefined();
    expect([t.decided, t.note]).toEqual(["approved", "+1 −1 · approved"]);
    expect(calls.map((c) => c.path)).toEqual(["/m/v1/folders/f_1/tools/edit", "/m/v1/folders/f_1/actions/a_1"]);
    expect(calls[1]!.body).toEqual({ approve: true, always: false });
    expect(redraws).toBe(2);
  });

  it("tells the model when the user denies, and stopping denies what waits", async () => {
    answer = (path) => (path.includes("/tools/") ? { pending: { id: "a_2", kind: "run", command: "rm -rf build" } } : { result: { denied: true } });
    const t: Turn = { role: "tool", tool_call_id: "c1", content: "" };
    const done = workAgent(folder).exec(call("run", { command: "rm -rf build" }), t, ctx());
    await new Promise((r) => setTimeout(r, 0));
    denyAll();
    expect(await done).toBe("The user denied this command.");
    expect(t.decided).toBe("denied");
  });

  it("allows a command from now on when the user says always", async () => {
    calls.length = 0;
    answer = (path) => (path.includes("/tools/") ? { pending: { id: "a_3", kind: "run", command: "npm test" } } : { result: { exit: 0, seconds: 1, output: "ok" } });
    const { rules } = await import("../src/renderer/work");
    const t: Turn = { role: "tool", tool_call_id: "c1", content: "" };
    const done = workAgent(folder).exec(call("run", { command: "npm test" }), t, ctx());
    await new Promise((r) => setTimeout(r, 0));
    decideAction("a_3", true, true);
    expect(await done).toMatch(/^exit 0/);
    expect(calls[1]!.body).toEqual({ approve: true, always: true });
    expect(rules.get("f_1")?.allow).toEqual(["npm test"]);
    expect(workAgent(folder).mode).toBe("Edits and commands ask first");
    rules.set("f_1", { auto_edit: true, allow: [] });
    expect(workAgent(folder).mode).toMatch(/^Edits apply without asking/);
    expect(describeResult("edit", { path: "a", added: 1, removed: 0, auto: true }).note).toBe("+1 −0 · applied");
  });

  it("sends tools to the folder's machine, whichever machine runs the model", async () => {
    calls.length = 0;
    answer = () => ({ result: { path: "a", from: 1, lines: 1, total: 1, text: "1\tx" } });
    const t: Turn = { role: "tool", tool_call_id: "c1", content: "" };
    await workAgent({ ...folder, machine: "m_pc" }).exec(call("read", { path: "a" }), t, ctx());
    expect(calls.map((c) => c.machine)).toEqual(["m_pc"]);
  });

  it("hands a task to a read-only helper and answers its findings", async () => {
    const t: Turn = { role: "tool", tool_call_id: "c1", content: "" };
    let asked: { tools: string[]; task: string } | null = null;
    const r = await workAgent(folder).exec(call("task", { task: "where is greet defined?" }), t, ctx(() => {}, async (a, task) => {
      asked = { tools: (a.tools as { function: { name: string } }[]).map((x) => x.function.name), task };
      return { answer: "greet.py line 1", steps: 2 };
    }));
    expect(r).toBe("greet.py line 1");
    expect(t.note).toBe("2 steps");
    expect(asked).toEqual({ tools: ["read", "search", "list"], task: "where is greet defined?" });
    expect(await helperAgent(folder).exec(call("edit", { path: "a", old: "", new: "x" }), t, ctx())).toMatch(/only list, search and read/);
  });

  it("describes results for the model and the row", () => {
    expect(describeResult("search", { hits: [{ path: "a.ts", line: 3, text: "legend" }] })).toEqual({ text: "a.ts:3: legend", note: "1 hit" });
    expect(describeResult("run", { exit: 0, seconds: 4.21, output: "ok" }).note).toBe("exit 0 · 4.2 s");
    expect(describeResult("run", { exit: null, timed_out: true, seconds: 300, output: "" }).text).toMatch(/^stopped at the time limit/);
    expect(describeResult("read", { path: "a.ts", from: 2, lines: 2, total: 9, text: "2\tb\n3\tc" }).text).toBe("a.ts lines 2-3 of 9\n2\tb\n3\tc");
    const row = workAgent(folder).row(call("search", { query: "legend", path: "src" }));
    expect([row.verb, row.arg]).toEqual(["Searched", '"legend" in src']);
  });

  it("groups chats by folder, folders first", () => {
    const g = groups([
      { id: "c_1", title: "plain", folder: null, updated: 3 },
      { id: "c_2", title: "fix", folder, updated: 2 },
      { id: "c_3", title: "notes", folder, updated: 1 },
    ]);
    expect(g.map((x) => [x.folder?.id ?? null, x.chats.map((c) => c.title)])).toEqual([["f_1", ["fix", "notes"]], [null, ["plain"]]]);
  });

  it("marks changed files as git reports them", () => {
    expect([" M", "??", "A ", " D", "R "].map(changeMark)).toEqual(["M", "U", "A", "D", "R"]);
  });
});

describe("context", async () => {
  const { compact, usedTokens } = await import("../src/renderer/agent");
  const long = "x".repeat(2000);
  const convo = (): Turn[] => [
    { role: "user", content: "first" },
    { role: "assistant", content: "", tool_calls: [{ id: "a", type: "function", function: { name: "read", arguments: "{}" } }] },
    { role: "tool", tool_call_id: "a", content: long },
    { role: "assistant", content: "done", usage: { prompt: 6000, completion: 500 } },
    { role: "user", content: "second" },
    { role: "tool", tool_call_id: "b", content: long },
  ];

  it("counts what the server counted at the last round", () => {
    expect(usedTokens(convo())).toBe(6500);
    expect(usedTokens([{ role: "user", content: "hi" }])).toBe(0);
  });

  it("shortens old long tool results once the context is mostly used, and only once", () => {
    const t = convo();
    expect(compact(t, 100000)).toBe(0);
    expect(compact(t, 8000)).toBe(1);
    expect(t[2]!.content).toMatch(/^x{300}\n\[shortened/);
    expect(t[2]!.compacted).toBe(true);
    expect(t[5]!.content).toBe(long);
    expect(compact(t, 8000)).toBe(0);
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
  const { userContent, messages } = await import("../src/renderer/agent");
  const { readAttachment } = await import("../src/renderer/convo");
  it("sends text files in fenced blocks and images as parts", () => {
    const t: Turn = { role: "user", content: "look", files: [{ name: "a.py", size: 4, text: "x=1" }] };
    expect(userContent(t)).toBe("look\n\na.py:\n```\nx=1\n```");
    t.files!.push({ name: "s.png", size: 3, image: "data:image/png;base64,AAA" });
    expect(userContent(t)).toEqual([{ type: "text", text: "look\n\na.py:\n```\nx=1\n```" }, { type: "image_url", image_url: { url: "data:image/png;base64,AAA" } }]);
    expect(messages([t], null)[0]!.content).toEqual(userContent(t));
  });
  it("reads text and images, and refuses what cannot go", async () => {
    expect(await readAttachment(new File(["hello"], "n.txt", { type: "text/plain" }), true)).toEqual({ name: "n.txt", size: 5, text: "hello" });
    const img = await readAttachment(new File([new Uint8Array([1, 2, 3])], "s.png", { type: "image/png" }), true);
    expect(img.image).toBe("data:image/png;base64,AQID");
    await expect(readAttachment(new File([new Uint8Array([1])], "s.png", { type: "image/png" }), false)).rejects.toThrow(/does not read images/);
    await expect(readAttachment(new File([new Uint8Array([0, 1, 2])], "b.bin"), true)).rejects.toThrow(/not a text file/);
  });
});

describe("chat titles", async () => {
  const { cleanTitle } = await import("../src/renderer/convo");
  it("keeps the title line alone", () => {
    expect(cleanTitle('"Fixing the greeting test."\nMore')).toBe("Fixing the greeting test");
    expect(cleanTitle("Title: KV cache basics")).toBe("KV cache basics");
    expect(cleanTitle("<think>x</think>\n**GPU terms list**")).toBe("GPU terms list");
  });
  it("writes titles in sentence case and keeps acronyms and file names", () => {
    expect(cleanTitle("Multi-Helper Billing and Shipping Lookup")).toBe("Multi-helper billing and shipping lookup");
    expect(cleanTitle("KV Cache in Transformer Models")).toBe("KV cache in transformer models");
    expect(cleanTitle("Fixing greet.py Test Failure")).toBe("Fixing greet.py test failure");
    expect(cleanTitle("what is vLLM")).toBe("What is vLLM");
  });
});


describe("storage and caches", async () => {
  const { limitWords, cacheUse, folders } = await import("../src/renderer/views/storage");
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
