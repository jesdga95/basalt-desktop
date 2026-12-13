import { describe, expect, it } from "vitest";
import { BUDGETS, fit, levels, think } from "../src/renderer/thinking";

describe("thinking levels", () => {
  it("map to budgets on a model without levels of its own", () => {
    expect(levels("qwen4")?.map((l) => l.name)).toEqual(["Off", "Low", "Medium", "High"]);
    expect(think("qwen4", "off")).toBe("off");
    expect(think("qwen4", "low")).toEqual({ budget: BUDGETS.low });
    expect(think("qwen4", "medium")).toEqual({ budget: BUDGETS.medium });
    expect(think("qwen4", "high")).toEqual({ budget: BUDGETS.high });
  });
  it("use the model's own levels and names where it has them", () => {
    expect(levels("inkling2")?.map((l) => l.id)).toEqual(["off", "minimal", "low", "medium", "high", "max"]);
    expect(think("inkling2", "minimal")).toEqual({ effort: "minimal" });
    expect(think("ernie55", "max")).toEqual({ effort: "max" });
    expect(think("ernie55", "minimal")).toEqual({ effort: "medium" }); // a level the model lacks falls to its middle
    expect(fit("qwen4", "max")).toBe("medium");
  });
  it("offer no picker without a model", () => { expect(levels("")).toBeNull(); });
});
