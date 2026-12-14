import { describe, expect, it } from "vitest";
import { alternatives, cardSegs, ctxWord, fixes, hostSegs, kvTable, longest, measuringCell, rowFit, runsMode, split, verdict, whyLine, type FitAnswer } from "../src/renderer/fit";
import plans from "./fit-plans.json";
import fake from "./fit-plans-fake.json";

// real plans from the engine: Qwen4-35B-A3B at 262K int8 on a 16 GB card (experts in RAM) and with a 5060 Ti beside a
// 5090, and Gemma-4-31B on the 16 GB card, where its weights do not fit
const ram = plans.ram as FitAnswer, peer = plans.peer as FitAnswer, no = plans.no as FitAnswer;
const two = { kv: ["", "fp16", "int8", "nvfp4"], gpus: [{ value: "0", label: "RTX 5090", total: 32607 }, { value: "1", label: "RTX 5060 Ti", total: 16311 }], modes: ["peer", "split"] };
// fake plans from the stand-in engine (tools/fake-engine) on the e2e's 4-card box (two RTX 5090s, two RTX 5060 Tis) and
// 8-card box (an RTX 5090, seven RTX 5060 Tis)
const f4peer = fake["four-peer"] as FitAnswer, f4split = fake["four-split"] as FitAnswer, f4no = fake["four-no"] as FitAnswer;
const f8split = fake["eight-split"] as FitAnswer, f8peer = fake["eight-peer"] as FitAnswer;
const card = (i: number, label: string, total: number) => ({ value: String(i), label, total });
const four = { kv: ["", "fp16", "int8", "nvfp4"], gpus: [card(0, "RTX 5090", 32607), card(1, "RTX 5090", 32607), card(2, "RTX 5060 Ti", 16311), card(3, "RTX 5060 Ti", 16311)], modes: ["peer", "split"] };
const eight = { ...four, gpus: [card(0, "RTX 5090", 32607), ...[1, 2, 3, 4, 5, 6, 7].map((i) => card(i, "RTX 5060 Ti", 16311))] };

describe("fit verdicts", () => {
  it("name the verdict, its colour and the cards", () => {
    expect(verdict(ram)).toEqual({ st: "starting", word: "Fits, some experts in RAM" });
    expect(verdict(peer)).toEqual({ st: "ready", word: "Fits across the cards" });
    expect(verdict(no)).toEqual({ st: "offline", word: "Doesn't fit" });
    expect(verdict(undefined)).toEqual({ st: "starting", word: "Measuring on your hardware" });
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
    expect(segs.find((s) => s.kind === "kv")?.label).toBe("KV 0.1 GB");
    const side = cardSegs(peer.memory!.cards[1], peer.memory!);
    // the peer's 3 MB of runtime would read 0.0 GB: left out
    expect(side.map((s) => s.kind)).toEqual(["taken", "experts", "reserve"]);
    expect(side.find((s) => s.kind === "experts")?.label).toBe("Expert copies 88%");
  });
  it("draws one KV figure: what the plan backs, which a full pool makes the whole context", () => {
    const m = structuredClone(peer.memory!);
    m.cards[0].kv = { bytes: 0, per_token: 12100, full: 3 * 1024 ** 3 };
    const none = cardSegs(m.cards[0], m).find((s) => s.kind === "kv");
    expect(none).toBeUndefined();
    m.cards[0].kv.bytes = 1024 ** 3;
    const kv = cardSegs(m.cards[0], m).find((s) => s.kind === "kv")!;
    expect(kv.label).toBe("KV 1.0 GB");
    expect(kv.bytes).toBe(1024 ** 3);
    m.cards[0].kv.bytes = m.cards[0].kv.full;
    expect(cardSegs(m.cards[0], m).find((s) => s.kind === "kv")!.label).toBe("KV 3.0 GB");
  });
  it("call the RAM's experts a copy when no expert is only there", () => {
    const m = structuredClone(ram.memory!);
    m.host.experts = 0;
    expect(hostSegs(m)[0].label).toMatch(/^Expert copy /);
  });
  it("show the experts read from RAM", () => {
    expect(hostSegs(ram.memory!)[0].label).toBe("Experts 17 GB");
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
    const draft = { ctx: 32768, kv: "fp8", gpu: "1", mode: "" };
    expect(alternatives(no, draft, two).map((f) => f.label)).toEqual(["Use the RTX 5090", "Add the RTX 5090"]);
    // only what the engine planned as a start that fits is offered
    const tried = new Map([["Use the RTX 5090", ram], ["Add the RTX 5090", no]]);
    expect(fixes(no, draft, two, tried)).toEqual([{ label: "Use the RTX 5090", set: { gpu: "0" } }]);
  });
  it("offer a shorter context and the KV formats that start at this one", () => {
    const tight = structuredClone(ram);
    tight.memory!.verdict = "no";
    tight.memory!.context = 1048576;
    tight.memory!.largest_context.nvfp4.starts = 1048576;
    expect(fixes(tight, { ctx: 1048576, kv: "int8", gpu: "0", mode: "" }, two)).toEqual([
      { label: "Use 512K context", set: { ctx: "524288" } },
      { label: "Switch KV to nvfp4", set: { kv: "nvfp4" } },
    ]);
  });
  it("offer nothing for a start that fits", () => {
    expect(fixes(ram, { ctx: 262144, kv: "int8", gpu: "1", mode: "" }, two)).toEqual([]);
    expect(alternatives(ram, { ctx: 262144, kv: "int8", gpu: "1", mode: "" }, two)).toEqual([]);
  });
});

describe("catalog rows", () => {
  it("say the fit in a few words, with no bars", () => {
    expect(rowFit(ram).text).toBe("Experts in RAM · 256K context");
    expect(rowFit(peer).text).toBe("Fits · 256K context");
    expect(rowFit(no).text).toBe("Doesn't fit");
    expect(rowFit({ memory: null, reason: "deepseek has no dry run" })).toEqual({ st: "idle", text: "No fit preview", title: "No fit preview: deepseek has no dry run" });
    expect(rowFit({ update: "Update the engine to see the fit" }).text).toBe("No fit preview");
    expect(rowFit(undefined).text).toBe("Measuring\u2026");
  });
});

describe("a catalog model's planned context", () => {
  it("is the one its row shows, and a tier's empty workspace is left out", () => {
    // an expert-tier model with no recommended setup, planned at its longest context (the Manager's at_longest)
    const m = structuredClone(ram.memory!);
    m.context = 1048576;
    m.kv = "fp8";
    m.largest_context = { fp8: { starts: 1048576, fits: 0 } };
    m.cards[0].workspace = 10 * 1024 ** 2;
    m.cards[0].runtime = 0;
    const a: FitAnswer = { ...ram, memory: m };
    expect(rowFit(a).text).toBe(`Experts in RAM · ${ctxWord(m.context)} context`);
    expect(rowFit(a).text).toBe("Experts in RAM · 1M context");
    expect(cardSegs(m.cards[0], m).map((s) => s.kind)).not.toContain("work");
    for (const x of [ram, peer, f4peer, f4split, f8split]) expect(rowFit(x).text).toContain(`${ctxWord(x.memory!.context)} context`);
  });
  it("keeps experts that read 0% in the bar and out of the legend", () => {
    const m = structuredClone(ram.memory!);
    m.cards[0].experts = { ...m.cards[0].experts, count: Math.floor(m.experts.total / 300) || 1, bytes: 512 * 1024 ** 2 };
    const segs = cardSegs(m.cards[0], m), e = segs.find((s) => s.kind === "experts");
    expect(e?.quiet).toBe(true);
    const html = split({ ...ram, memory: m });
    expect(html).toContain('class="fs-experts" style=');
    expect(html).not.toContain("</i>Experts 0%");
    m.cards[0].experts.count = Math.ceil(m.experts.total / 50);
    expect(cardSegs(m.cards[0], m).find((s) => s.kind === "experts")?.quiet).toBe(false);
    expect(split({ ...ram, memory: m })).toContain("</i>Experts 2%");
  });
});

describe("four and eight cards (fake plans)", () => {
  it("draw one bar per card, thinner, with one legend after them", () => {
    for (const [a, n] of [[f4peer, 4], [f4split, 4], [f8split, 8]] as const) {
      const html = split(a);
      expect(html.match(/class="fit-mid"/g)?.length).toBe(n + (a.memory!.host.total ? 1 : 0));
      expect(html.match(/class="fit-big"/g)).toBeNull();
      expect(html.match(/class="fit-legend"/g)?.length).toBe(1);
    }
    expect(split(f4split)).toContain("4 cards, the layers divided between them (split)");
    expect(split(f4peer)).toContain("4 cards, the main card and its peers");
    expect(split(f8split).match(/RTX 5060 Ti/g)?.length).toBe(7);
    // two cards keep a legend each
    expect(split(peer).match(/class="fit-legend"/g)?.length).toBe(3);
  });
  it("name the verdict across the cards", () => {
    expect(verdict(f4split)).toEqual({ st: "ready", word: "Fits across the cards" });
    expect(verdict(f8split).word).toBe("Fits across the cards");
    expect(rowFit(f4peer).text).toBe("Fits · 1M context");
  });
  it("tell a card count the mode refuses from a mode the model does not run", () => {
    expect(f8peer.memory).toBeNull();
    expect(runsMode(f8peer)).toBe(true);
    expect(verdict(f8peer)).toEqual({ st: "idle", word: "No fit preview", detail: "gpu-mode peer: Qwen4-35B-A3B takes at most 4 cards (the main card and 3 peers); gpu names 8" });
    expect(runsMode({ error: "gpu-mode split: GLM-5.2 does not run it; it runs peer" })).toBe(false);
    expect(runsMode(f4split)).toBe(true);
  });
  it("offer the bigger card, one more card, and the other mode, when the engine plans them as fitting", () => {
    const draft = { ctx: 524288, kv: "fp16", gpu: "2", mode: "peer" };
    const alts = alternatives(f4no, draft, four);
    expect(alts).toEqual([
      { label: "Use the RTX 5090", set: { gpu: "0" } },
      { label: "Add the RTX 5090", set: { gpu: "0,2", mode: "peer" } },
    ]);
    const tried = new Map(alts.map((f) => [f.label, f4peer]));
    expect(fixes(f4no, draft, four, tried).map((f) => f.label)).toEqual(["Use the RTX 5090", "Add the RTX 5090", "Use 256K context"]);
    // two cards picked: the other mode the model runs
    const pair = { ctx: 524288, kv: "fp16", gpu: "2,3", mode: "peer" };
    expect(alternatives(f4no, pair, four).map((f) => f.label)).toEqual(["Add the RTX 5090", "Run them as split"]);
    expect(alternatives(f4no, pair, { ...four, modes: ["peer"] }).map((f) => f.label)).toEqual(["Add the RTX 5090"]);
  });
  it("offer split when peer refuses eight cards", () => {
    const draft = { ctx: 1048576, kv: "fp16", gpu: "all", mode: "peer" };
    const alts = alternatives(f8peer, draft, eight);
    expect(alts).toEqual([{ label: "Run them as split", set: { mode: "split" } }]);
    expect(fixes(f8peer, draft, eight, new Map([["Run them as split", f8split]]))).toEqual(alts);
  });
});

describe("while a plan runs", () => {
  it("says it is measuring beside the pulsing starting mark", () => {
    expect(measuringCell()).toMatch(/hs starting[\s\S]*Measuring\u2026/);
    expect(measuringCell()).not.toMatch(/spin|dot|pill/);
  });
  it("says what the running model frees on restart, only when the plan counted it", () => {
    expect(split(peer)).not.toContain("frees on restart");
    const m = peer.memory as NonNullable<FitAnswer["memory"]>;
    const freed = { ...peer, memory: { ...m, cards: m.cards.map((c, i) => ({ ...c, reclaimed: i === 0 ? 21504 * 1048576 : 0 })) } };
    expect(split(freed)).toContain("Counts the 21 GB the running model frees on restart.");
  });
});
