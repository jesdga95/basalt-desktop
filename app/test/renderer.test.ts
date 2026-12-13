import { describe, expect, it } from "vitest";
import { hero, midCut, short, size } from "../src/renderer/dom";
import { render, split } from "../src/renderer/markdown";
import { messages, run, toolDeltas, type Turn } from "../src/renderer/agent";
import { bestHeading, liveState, plainLine, SALTY, SALTY_LAST_ROUND, SALTY_MAX_ROUNDS, snapshot } from "../src/renderer/salty";

describe("numbers", () => {
  it("gives the hero's decimal point a narrow cell", () => {
    expect(hero("32.7K")).toBe('32<span class="pt">.</span>7K');
    expect(short(32715)).toBe("32.7K");
    expect(short(445.2)).toBe("445");
  });
  it("shows sizes in decimal units, as Hugging Face does", () => {
    expect(size(34384266513)).toBe("34.4 GB");
    expect(size(1.21e12)).toBe("1.21 TB");
  });
  it("cuts a long path in the middle", () => {
    const p = "/home/jay/poc/desktop/mvp/run/manager/basalt_config.json";
    const c = midCut(p, 40);
    expect(c.length).toBe(40);
    expect(c.endsWith("basalt_config.json")).toBe(true);
  });
});

describe("markdown", () => {
  it("shows raw HTML as text and only http links", () => {
    const out = render('<img src=x onerror=alert(1)> [a](javascript:alert(1)) [b](https://x.org)');
    expect(out).not.toContain("<img");
    expect(out).toContain("&lt;img");
    expect(out).not.toContain("javascript:");
    expect(out).toContain('href="https://x.org"');
  });
  it("splits a leading think block from the answer", () => {
    expect(split("", "<think>hmm</think>\n\nYes.")).toEqual({ think: "hmm", body: "Yes.", closed: true });
    expect(split("", "<think>still")).toEqual({ think: "still", body: "", closed: false });
  });
});

describe("Salty", () => {
  it("sends the system prompt and keeps only answered tool calls", () => {
    const turns: Turn[] = [
      { role: "user", content: "hi" },
      { role: "assistant", content: "", tool_calls: [{ id: "a", type: "function", function: { name: "live_state", arguments: "{}" } }] },
      { role: "tool", tool_call_id: "a", content: "state" },
      { role: "assistant", content: "", tool_calls: [{ id: "b", type: "function", function: { name: "search_docs", arguments: "{}" } }] },
    ];
    const m = messages(turns, SALTY);
    expect(m[0].role).toBe("system");
    expect(m.map((x) => x.role)).toEqual(["system", "user", "assistant", "tool"]);
    expect(messages(turns, null).map((x) => x.role)).toEqual(["user"]);
  });
  it("joins streamed tool call pieces by index", () => {
    const acc = toolDeltas([], [{ index: 0, id: "c1", function: { name: "read_doc", arguments: '{"pa' } }]);
    toolDeltas(acc, [{ index: 0, function: { arguments: 'th":"x.md"}' } }]);
    expect(acc[0]).toEqual({ id: "c1", type: "function", function: { name: "read_doc", arguments: '{"path":"x.md"}' } });
  });
  it("stops offering tools after the round budget", async () => {
    const turns: Turn[] = [{ role: "user", content: "q" }];
    const lasts: boolean[] = [];
    let execs = 0;
    const r = await run({
      turns, agent: SALTY, changed: () => {},
      exec: async () => { execs++; return "ok"; },
      stream: async (_m, sent, last) => {
        lasts.push(last);
        if (last) expect(sent[sent.length - 1].content).toBe(SALTY_LAST_ROUND);
        return last ? { finish: "stop", calls: [] } : { finish: "tool_calls", calls: [{ id: `c${lasts.length}`, type: "function", function: { name: "live_state", arguments: "{}" } }] };
      },
    });
    expect(r).toBe("done");
    expect(execs).toBe(SALTY_MAX_ROUNDS);
    expect(lasts.filter(Boolean).length).toBe(1);
  });
  it("runs neighbouring parallel calls together and the rest in order", async () => {
    const turns: Turn[] = [{ role: "user", content: "q" }];
    const call = (id: string, name: string) => ({ id, type: "function" as const, function: { name, arguments: "{}" } });
    const log: string[] = [];
    let rounds = 0;
    await run({
      turns, changed: () => {},
      agent: { ...SALTY, parallel: (c) => c.function.name === "read" },
      exec: async (c) => { log.push(`start ${c.id}`); await new Promise((r) => setTimeout(r, c.id === "a" ? 20 : 1)); log.push(`end ${c.id}`); return c.id; },
      stream: async () => (rounds++ ? { finish: "stop", calls: [] } : { finish: "tool_calls", calls: [call("a", "read"), call("b", "read"), call("c", "edit"), call("d", "read")] }),
    });
    expect(log).toEqual(["start a", "start b", "end b", "end a", "start c", "end c", "start d", "end d"]);
    expect(turns.filter((t) => t.role === "tool").map((t) => t.content)).toEqual(["a", "b", "c", "d"]);
  });
  it("describes the state frame like the console", () => {
    const frame = {
      engine: { model: "qwen4", max_context: 262144, expert_slots: 10, expert_total: 10 },
      live: { tok_s: 441.2, slots: { total: 4 } }, slots: [{ is_processing: true }],
      hardware: { gpus: [{ index: 0, mem_used: 29.4 * 1024 ** 3, mem_total: 32 * 1024 ** 3 }] },
      hardware_static: { gpus: [{ name: "NVIDIA GeForce RTX 5090" }] },
      requests: [{ prompt_tokens: 1000, reused: 500, decode_tok_s: 440 }], best: { decode: { tok_s: 452 } },
    };
    const s = snapshot(frame, "qwen4", "12:00:00");
    expect(s).toContain("GPU 0 RTX 5090 (29.4 of 32.0 GiB VRAM used)");
    expect(s).toContain("Decode: recent 441.2 tok/s, best 452.0 tok/s");
    expect(s).toContain("Context and slots: context 262144 tokens, 4 slots (1 busy)");
    expect(s).toContain("Expert lookups of the last request: VRAM 100%");
    expect(liveState(s, { config: { version: 2 }, config_path: "/c.json", command_line: ["--port", "1"] })).toContain("Command line: --port 1");
  });
  it("turns a docs hit into one plain line and finds the matching heading", () => {
    expect(plainLine("...| `kv` | engine | KV storage. More here.")).toBe("kv engine KV storage.");
    const hits = [{ path: "a.md", heading: "Sampling", snippet: "" }, { path: "b.md", heading: "KV cache", snippet: "" }];
    expect(bestHeading("which kv cache format", hits)?.path).toBe("b.md");
    expect(bestHeading("hello", hits)).toBeNull();
  });
});
