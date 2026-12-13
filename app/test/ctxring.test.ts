import { describe, expect, it } from "vitest";
import { ring } from "../src/renderer/ctxring";

describe("context ring", () => {
  it("reads the use against the point where the agent shortens old results", () => {
    const r = ring(3400, 262144, true, 0.7);
    expect(r.tip).toBe("3.4K of 262K tokens");
    expect(r.pct).toBe(Math.round((3400 / (262144 * 0.7)) * 100));
    expect(r.amber).toBe(false);
    expect(r.limit).toContain("shortens old tool results");
    expect(r.limit).toContain("184K");
  });
  it("turns amber past 80% of that point and stops at the full ring", () => {
    expect(ring(0.85 * 0.7 * 100000, 100000, true, 0.7).amber).toBe(true);
    expect(ring(0.79 * 0.7 * 100000, 100000, true, 0.7).amber).toBe(false);
    expect(ring(90000, 100000, true, 0.7).frac).toBe(1);
  });
  it("says so when the count is an estimate", () => {
    expect(ring(900, 8192, false, 0.7).tip).toBe("About 900 of 8K tokens");
  });
  it("falls back to the whole window when the agent reports no point", () => {
    const r = ring(50000, 100000, true, 0);
    expect(r.pct).toBe(50);
    expect(r.limit).not.toContain("shortens");
  });
});
