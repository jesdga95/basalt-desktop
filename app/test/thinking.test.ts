import { describe, expect, it } from "vitest";
import { chatLevel, fit, levels, rememberLevel, takesImages, think } from "../src/renderer/thinking";

// the levels come from the engine: the loaded model's row's reasoning.supported_efforts, highest first, none last
const frame = (efforts?: string[]) => ({ models: [{ id: "qwen4", status: { value: "loaded" }, ...(efforts ? { reasoning: { supported_efforts: efforts } } : {}) }] });

describe("thinking levels", () => {
  it("offer Off, then the engine's tiers from the lowest", () => {
    const f = frame(["xhigh", "high", "low", "none"]);
    expect(levels("qwen4", f)?.map((l) => l.name)).toEqual(["Off", "Low", "High", "Extra high"]);
    expect(levels("qwen4", f)?.map((l) => l.says)).toEqual(["Answers straight away", "Thinks briefly", "Thinks hard", "Thinks longest"]);
    expect(levels("qwen4", frame(["max", "high", "medium", "low", "minimal", "none"]))?.map((l) => l.id)).toEqual(["off", "minimal", "low", "medium", "high", "max"]);
  });
  it("send a tier by name, Off as off, and nothing before a pick", () => {
    const f = frame(["xhigh", "high", "low", "none"]);
    expect(think("qwen4", f, "xhigh")).toEqual({ effort: "xhigh" });
    expect(think("qwen4", f, "off")).toBe("off");
    expect(think("qwen4", f, "")).toBeUndefined();
    // a level this model lacks (picked on another) falls back to the template's default
    expect(fit("qwen4", f, "medium")).toBe("");
    expect(think("qwen4", f, "medium")).toBeUndefined();
  });
  it("offer Off and On when the engine reports no tiers", () => {
    expect(levels("qwen4", frame())?.map((l) => l.name)).toEqual(["Off", "On"]);
    expect(think("qwen4", frame(), "on")).toBe("on");
  });
  it("offer no picker without a model", () => { expect(levels("", frame())).toBeNull(); });
});

describe("the picked level", () => {
  it("carries over to a new chat, and each chat keeps its own", () => {
    const m = new Map<string, string>();
    (globalThis as { localStorage?: unknown }).localStorage = { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) };
    expect(chatLevel(null)).toBe("");
    rememberLevel("a", "high");
    expect(chatLevel(null)).toBe("high");
    expect(chatLevel("b")).toBe("high");
    rememberLevel("b", "off");
    expect(chatLevel("a")).toBe("high");
    expect(chatLevel(null)).toBe("off");
  });
});

describe("image input", () => {
  // the engine's row says it: architecture.input_modalities lists "image" when vision is on
  const row = (input_modalities?: string[]) => ({ models: [{ id: "qwen4", ...(input_modalities ? { architecture: { input_modalities } } : {}) }] });
  it("is read from the model's row", () => {
    expect(takesImages("qwen4", row(["text", "image"]))).toBe(true);
    expect(takesImages("qwen4", row(["text"]))).toBe(false);
    expect(takesImages("qwen4", row())).toBe(false);
    expect(takesImages("other", row(["text", "image"]))).toBe(false);
    expect(takesImages("qwen4", null)).toBe(false);
  });
});
