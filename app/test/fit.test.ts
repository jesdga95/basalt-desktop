import { describe, expect, it } from "vitest";
import { cardSegs, ctxWord, fixes, hostSegs, kvTable, longest, miniBars, split, verdict, whyLine, type FitAnswer } from "../src/renderer/fit";
import plans from "./fit-plans.json";

// real plans from the engine: Qwen4-35B-A3B at 262K int8 on a 16 GB card (experts in RAM) and with a 5060 Ti beside a
// 5090, and Gemma-4-31B on the 16 GB card, where its weights do not fit
const ram = plans.ram as FitAnswer, peer = plans.peer as FitAnswer, no = plans.no as FitAnswer;
const two = { kv: ["", "fp16", "int8", "nvfp4"], gpus: [{ value: "0", label: "RTX 5090", total: 32607 }, { value: "1", label: "RTX 5060 Ti", total: 16311 }] };

describe("fit verdicts", () => {
  it("name the verdict, its colour and the cards", () => {
    expect(verdict(ram)).toEqual({ st: "starting", word: "Fits, some experts in RAM" });
    expect(verdict(peer)).toEqual({ st: "ready", word: "Fits across the cards" });
    expect(verdict(no)).toEqual({ st: "offline", word: "Does not fit" });
    expect(verdict(undefined).st).toBe("idle");
  });
  it("ask for an engine update when the plan has no memory section, and say why a model has none", () => {
    expect(verdict({ update: "Update the engine to see the fit" })).toEqual({ st: "idle", word: "Update the engine to see the fit" });
    expect(verdict({ memory: null, reason: "deepseek has no dry run" })).toEqual({ st: "idle", word: "No fit preview", detail: "deepseek has no dry run" });
  });
  it("give the longest context that starts with the plan's KV format", () => {
    expect(ctxWord(longest(ram.memory!))).toBe("955K");
    expect(ctxWord(longest(peer.memory!))).toBe("1M");
    expect(longest(no.memory!)).toBe(0);
  });
});

describe("fit bars", () => {
  it("lay a card out in placement order and leave out what is empty", () => {
    const segs = cardSegs(peer.memory!.cards[0], peer.memory!);
    expect(segs.map((s) => s.kind)).toEqual(["taken", "weights", "kv", "work", "experts", "reserve"]);
    expect(segs.find((s) => s.kind === "experts")?.label).toBe("Experts 100%");
    expect(segs.find((s) => s.kind === "kv")?.label).toBe("KV 0.1 GB now, 3.0 GB full");
    const side = cardSegs(peer.memory!.cards[1], peer.memory!);
    expect(side.map((s) => s.kind)).toEqual(["taken", "work", "experts", "reserve"]);
    expect(side.find((s) => s.kind === "experts")?.label).toBe("Experts 88%");
  });
  it("show the experts read from RAM", () => {
    expect(hostSegs(ram.memory!)[0].label).toBe("Experts 17 GB");
    expect(miniBars(ram).match(/class="fit-bar[ "]/g)?.length).toBe(2);
    expect(miniBars(peer).match(/class="fit-bar[ "]/g)?.length).toBe(2);
  });
  it("say by how much a card is over", () => {
    const html = split(no);
    expect(html).toContain("RTX 5060 Ti");
    expect(html).toMatch(/over by 8\.1 GB/);
  });
  it("list every KV format's longest context, the plan's own marked", () => {
    const html = kvTable(ram.memory!);
    const rows = [...html.matchAll(/<tr( class="on")?><td>(.*?)<\/td><td>(.*?)<\/td><td>(.*?)<\/td><\/tr>/g)].map((r) => [r[2], r[3], r[4], !!r[1]]);
    expect(rows[0]).toEqual(["fp16", "525K", "None", false]);
    expect(rows.find((r) => r[3])?.[0]).toBe("int8");
  });
});

describe("why a start does not fit", () => {
  it("says it in a sentence from the plan's numbers, never the engine's words", () => {
    expect(whyLine(no)).toBe("The model's weights take 21 GB, more than the RTX 5060 Ti has free (14 GB).");
    const kv = structuredClone(ram);
    kv.memory!.verdict = "no";
    kv.memory!.cards[0].kv.full = 24 * 1024 ** 3;
    kv.memory!.context = 1048576;
    expect(whyLine(kv)).toBe("1M context with int8 KV needs 24 GB of KV cache, more than the RTX 5060 Ti has left.");
    kv.memory!.cards[0].kv.full = 2 * 1024 ** 3;
    expect(whyLine(kv)).toBe("1M context with int8 KV leaves the RTX 5060 Ti too little room for the experts it must hold.");
    expect(whyLine(ram)).toBe("");
  });
});

describe("fit fixes", () => {
  it("offer the bigger card when the weights do not fit on the one picked", () => {
    expect(fixes(no, { ctx: 32768, kv: "fp8", gpu: "1" }, two)).toEqual([{ label: "Use the RTX 5090", field: "gpu", value: "0" }]);
  });
  it("offer a shorter context and the KV formats that start at this one", () => {
    const tight = structuredClone(ram);
    tight.memory!.verdict = "no";
    tight.memory!.context = 1048576;
    tight.memory!.largest_context.nvfp4.starts = 1048576;
    expect(fixes(tight, { ctx: 1048576, kv: "int8", gpu: "0" }, two)).toEqual([
      { label: "Use 512K context", field: "ctx", value: "524288" },
      { label: "Switch KV to nvfp4", field: "kv", value: "nvfp4" },
    ]);
  });
  it("offer nothing for a start that fits", () => {
    expect(fixes(ram, { ctx: 262144, kv: "int8", gpu: "1" }, two)).toEqual([]);
  });
});
