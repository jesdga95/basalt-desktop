import { describe, expect, it } from "vitest";
import { cardsValue, draftEntry, switchHtml, kindOf, MODE_HINT, peerMost, pickerHtml, planHtml, refusalOf, verdictOf } from "../src/renderer/modelsettings";
import type { FitAnswer } from "../src/renderer/fit";
import plans from "./fit-plans.json";
import fake from "./fit-plans-fake.json";

const ram = plans.ram as FitAnswer, peer = plans.peer as FitAnswer, no = plans.no as FitAnswer;
const f4split = fake["four-split"] as FitAnswer;

describe("a model's settings", () => {
  it("shows a setting as its value and hint, and its menu with a check on the picked item", () => {
    const opts = [{ value: "int8", label: "int8", hint: "Near-lossless" }, { value: "fp16", label: "fp16", hint: "Full precision" }];
    const shut = pickerHtml("kv", "KV cache", opts, ["int8"], false, "int8", "Near-lossless");
    expect(shut).toContain('aria-expanded="false"');
    expect(shut).not.toContain("ms-menu");
    const open = pickerHtml("kv", "KV cache", opts, ["int8"], true, "int8", "Near-lossless");
    expect(open.match(/aria-selected="true"/g)).toHaveLength(1);
    expect(open.match(/<svg width="14"/g)).toHaveLength(1);
  });

  it("disables an item the engine refuses, saying why in place of its hint", () => {
    const html = pickerHtml("mode", "Card mode", [{ value: "peer", label: "Peer", hint: "Expert overflow", why: "Max 4 cards" }, { value: "split", label: "Split", hint: "Layers divided" }], ["split"], true, "Split", "Layers divided");
    expect(html).toMatch(/data-v="peer" disabled title="Max 4 cards"><span><\/span><span><b>Peer<\/b><small>Max 4 cards<\/small>/);
  });

  it("says the cards as names, all of them, or how many", () => {
    expect(cardsValue(["RTX 5090", "RTX 5060 Ti"], ["0", "1"], 2)).toBe("RTX 5090 + RTX 5060 Ti");
    expect(cardsValue(["a", "b", "c", "d"], ["0", "1", "2", "3"], 4)).toBe("All 4 cards");
    expect(cardsValue(["a", "b", "c"], ["0", "1", "2"], 8)).toBe("3 cards");
  });

  it("names the verdict and a short line under it", () => {
    expect(verdictOf(peer.memory!)).toMatchObject({ word: "Fits on the cards", line: "All VRAM" });
    expect(verdictOf(ram.memory!).word).toBe("Experts in RAM");
    expect(verdictOf(ram.memory!).line).toBe("51% in VRAM when full");
    expect(verdictOf(no.memory!).word).toBe("Doesn't fit");
    expect(verdictOf(no.memory!).line).toMatch(/^Short \d/);
  });

  it("measures and asks for an update centred, with no skeleton", () => {
    const m = planHtml({ kind: "measuring" });
    expect(m).toContain("Measuring on your hardware");
    expect(m).toContain("ms-pulse");
    expect(m).not.toMatch(/sk\b|spin/);
    const u = planHtml({ kind: "update" });
    expect(u).toMatch(/Fit preview[\s\S]*Needs v0\.7\.4[\s\S]*Update<\/button>/);
  });

  it("draws a bar per card with its legend up to two cards, and compact rows with one legend from three", () => {
    const two = planHtml({ kind: "plan", a: peer, fixes: [] });
    expect(two.match(/class="ms-dev"/g)!.length).toBe(peer.memory!.cards.length + 1);
    expect(two).toContain("Max context");
    const four = planHtml({ kind: "plan", a: f4split, fixes: [] });
    expect(four.match(/class="ms-crow[ "]/g)).toHaveLength(5);
    expect(four.match(/class="ms-legend"/g)).toHaveLength(1);
    expect(four).toMatch(/class="ms-crow" title="[^"]+"/);
  });

  it("says what the running model frees, under its card", () => {
    const m = peer.memory!;
    const freed = { ...peer, memory: { ...m, cards: m.cards.map((c, i) => ({ ...c, reclaimed: i === 0 ? 21504 * 1048576 : 0 })) } };
    expect(planHtml({ kind: "plan", a: freed, fixes: [] })).toContain("21 GB reclaimed");
  });

  it("reads the most cards peer takes from the engine's refusal", () => {
    expect(peerMost({ error: "gpu-mode peer: Qwen4-35B-A3B takes at most 4 cards (the main card and 3 peers); gpu names 8" } as FitAnswer)).toBe(4);
    expect(peerMost({ error: "something else" } as FitAnswer)).toBe(0);
  });

  const cards = ["0", "1"];
  const x = { ctx: "", kv: "", gpu: "all", mode: "peer", ple: "", pool: "" };

  it("names every card whenever a mode goes with them, even when the entry named none", () => {
    // the bug: all cards picked on an entry with no gpu sent no gpu but gpu-mode peer, which the engine reads as one card
    expect(draftEntry(x, cards, "")).toMatchObject({ gpu: "0,1", "gpu-mode": "peer" });
    expect(draftEntry(x, cards, "0")).toMatchObject({ gpu: "0,1", "gpu-mode": "peer" });
    expect(draftEntry({ ...x, gpu: "0,1", mode: "split" }, cards, "0")).toMatchObject({ gpu: "0,1", "gpu-mode": "split" });
  });

  it("sends no mode for one card, and an unset gpu is one card", () => {
    expect(draftEntry({ ...x, gpu: "1" }, cards, "0")).toMatchObject({ gpu: "1", "gpu-mode": null });
    expect(draftEntry({ ...x, gpu: "" }, cards, "")).toMatchObject({ gpu: null, "gpu-mode": null });
    expect(draftEntry({ ...x, gpu: "all" }, ["0"], "")).toMatchObject({ gpu: null, "gpu-mode": null });
  });

  it("says what peer does by the kind of model, never guessing", () => {
    expect(MODE_HINT("peer", "moe")).toBe("Expert overflow");
    expect(MODE_HINT("peer", "dense")).toBe("Prompt help");
    expect(MODE_HINT("split", "dense")).toBe("Layers divided");
    expect(MODE_HINT("split", "moe")).toBe("Layers divided");
    expect(MODE_HINT("peer", null)).toBe("Peer card");
  });

  it("takes the kind from the catalog row, else the plan's experts", () => {
    expect(kindOf(undefined, "dense")).toBe("dense");
    expect(kindOf(peer, "moe")).toBe("moe");
    expect(kindOf(peer, undefined)).toBe("moe");
    expect(kindOf({ memory: { ...peer.memory!, experts: { total: 0, bytes: 0 } } } as FitAnswer, undefined)).toBe("dense");
    expect(kindOf({ memory: { ...peer.memory!, experts: { total: 0, bytes: 0 } } } as FitAnswer, "moe")).toBe("moe");
    expect(kindOf(undefined, undefined)).toBeNull();
  });

  it("puts the engine's refusals in the app's words, and an unknown one behind a hover", () => {
    expect(refusalOf('gpu-mode peer: gpu names one card (gpu "0"); a mode needs two or more').line).toBe("Mode needs two cards");
    expect(refusalOf("gpu-mode peer: Qwen4-35B-A3B takes at most 4 cards (the main card and 3 peers); gpu names 8").line).toBe("Max 4 cards");
    expect(refusalOf("gpu-mode split: GLM-5.2 does not run it; it runs peer").line).toBe("Split not supported");
    expect(refusalOf("gpu 3: 2 GPUs are visible (0-1)").line).toBe("Card not found");
    const odd = refusalOf("the sky fell");
    expect(odd).toEqual({ line: "Engine said no", known: false });
    const html = planHtml({ kind: "plan", a: { error: "the sky fell" } as FitAnswer, fixes: [] });
    expect(html).toContain("<h3>Can't start like this</h3>");
    expect(html).toContain('<p title="the sky fell">Engine said no</p>');
    const known = planHtml({ kind: "plan", a: { error: 'gpu-mode peer: gpu names one card (gpu "0"); a mode needs two or more' } as FitAnswer, fixes: [] });
    expect(known).toContain("<p>Mode needs two cards</p>");
    expect(known).not.toContain("gpu names one card");
  });

  it("names the KV pool's switch by its state and says when experts leave as the KV grows", () => {
    expect(switchHtml("pool", "Preallocate", "Grows as used", false)).toContain('role="switch" aria-checked="false"');
    expect(switchHtml("pool", "Preallocate", "Full context held", true)).toContain('aria-checked="true"');
    expect(draftEntry({ ...x, pool: "full" }, cards, "0")).toMatchObject({ "kv-pool": "full" });
    expect(draftEntry(x, cards, "0")).toMatchObject({ "kv-pool": null });
    const m = structuredClone(ram.memory!);
    expect(verdictOf(m).line).toMatch(/^\d+% in VRAM when full$/);
    m.cards[0].experts.full = m.cards[0].experts.count;
    expect(verdictOf(m).line).toMatch(/^\d+% in VRAM$/);
  });
});
