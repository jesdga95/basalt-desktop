import { describe, expect, it } from "vitest";
import { BENCH_ORDER, benchBody, benchFiller, benchRow, benchSpec, benchTimings, rig } from "../src/renderer/bench";

// the same benchmark as the server dashboard's (serve/web/bench.js): order, payloads, filler and figures
describe("benchmark", () => {
  it("runs the four fixtures in the dashboard's fixed order with its payloads", () => {
    expect([...BENCH_ORDER]).toEqual(["conv", "struct", "prose", "prefill"]);
    const s = benchBody("struct", "qwen4", 1) as { max_tokens: number; temperature: number; chat_template_kwargs: unknown };
    expect([s.max_tokens, s.temperature]).toEqual([8192, 0]);
    expect(s.chat_template_kwargs).toEqual({ enable_thinking: false });
    const p = benchBody("prefill", "qwen4", 7) as { max_tokens: number; messages: { content: string }[] };
    expect(p.max_tokens).toBe(32);
    expect(p.messages[0].content.startsWith("Document 7:\n")).toBe(true);
  });
  it("fills the prefill with the same seeded text on every machine", () => {
    const f = benchFiller();
    expect(f.length).toBe(32700);
    expect(f).toBe(benchFiller());
    expect(f.split("\n")[0]).toMatch(/^\w+\t\t\d+\/(tcp|udp)\t\t# \w+/);
  });
  it("reads the server's timings, else usage over the wall clock (estimated)", () => {
    const t = benchTimings({ timings: { predicted_n: 300, predicted_per_second: 512, prompt_n: 40, prompt_per_second: 9000, draft_n: 200, draft_n_accepted: 150 } }, 1000)!;
    expect(benchRow("conv", t)).toEqual({ tps: 512, n: 300, acc: 75, len: 2, est: false });
    expect(benchRow("prefill", t)).toEqual({ tps: 9000, n: 40, est: false });
    const u = benchTimings({ usage: { completion_tokens: 100, prompt_tokens: 10 } }, 2000)!;
    expect([u.tps, u.est]).toEqual([50, true]);
    expect(benchTimings({}, 1000)).toBeNull();
    expect(benchSpec(10, 0, 0)).toBeNull();
  });
  it("names the rig from the state frame as the dashboard does", () => {
    const r = rig({ hardware_static: { gpus: [{ name: "NVIDIA GeForce RTX 5090" }, { name: "NVIDIA GeForce RTX 5060 Ti" }], cpu_name: "AMD Ryzen 9 9950X 16-Core Processor" },
      hardware: { ram_total: 128 * 1024 ** 3 }, live: { state: "idle" }, engine: { version: "0.7.3", commit: "4503d9a78a" }, models: [{ id: "qwen4", status: { value: "loaded" } }] });
    expect(r).toEqual({ model: "qwen4", ready: true, busy: false, gpu: "RTX 5090 + RTX 5060 Ti", cpu: "AMD Ryzen 9 9950X  /  128 GB RAM", build: "v0.7.3 · 4503d9a78a" });
  });
});
