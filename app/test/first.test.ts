import { describe, expect, it } from "vitest";
import { decodeRate, partText } from "../src/renderer/views/first";

describe("the speed on the Ready screen", () => {
  it("counts decode tokens over decode time, not the wait for the prompt", () => {
    // first token at 2000 ms (after a 2 s prefill), the 101st at 2250 ms: 100 tokens in 0.25 s
    expect(decodeRate(101, 2000, 2250)).toBeCloseTo(400, 6);
  });
  it("has no speed before two tokens or a stretch of time", () => {
    expect(decodeRate(0, null, 0)).toBeNull();
    expect(decodeRate(1, 10, 10)).toBeNull();
    expect(decodeRate(5, 10, 10)).toBeNull();
  });
});

describe("a part's progress", () => {
  it("is written in gigabytes as the prototype has it", () => {
    expect(partText(640e6, 840e6)).toBe("0.64 of 0.84 GB");
    expect(partText(10.3e9, 35.3e9)).toBe("10.3 of 35.3 GB");
  });
});
