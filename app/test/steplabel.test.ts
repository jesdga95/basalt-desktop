import { describe, expect, it, vi } from "vitest";

vi.stubGlobal("window", { basalt: { manager: { request: async () => ({}) }, agent: { request: async () => ({}), onEvent: () => () => {} }, window: { platform: "linux" } } });
const { stepLabel, STEP_LABELS } = await import("../src/renderer/views/engine");

describe("an engine job's step on the Versions row", () => {
  it("is a sentence-case label for every step the Manager sends, never the raw word", () => {
    for (const step of ["download", "python", "unpack", "check", "stop", "swap", "start", "health"]) {
      const label = stepLabel(step);
      expect(label).toBe(STEP_LABELS[step]);
      expect(label[0]).toBe(label[0].toUpperCase());
    }
  });
  it("capitalizes a step it does not know, and says Working with none", () => {
    expect(stepLabel("verify")).toBe("Verify");
    expect(stepLabel(undefined)).toBe("Working");
  });
});
