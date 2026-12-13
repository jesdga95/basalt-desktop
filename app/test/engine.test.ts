import { describe, expect, it } from "vitest";
import { modelName, requestSeries, spark } from "../src/renderer/views/series";

describe("engine page", () => {
  it("draws the last requests oldest first, and nothing under two points", () => {
    const reqs = [{ decode_tok_s: 300, prompt_tokens: 2000, reused: 1000, prompt_ms: 500 }, { decode_tok_s: 200, prompt_tokens: 100, reused: 100, prompt_ms: 9 }, { decode_tok_s: 100 }];
    const s = requestSeries(reqs);
    expect(s.dec).toEqual([100, 200, 300]);
    expect(s.pre).toEqual([2000]);
    expect(spark(s.pre)).toBe("");
    expect(spark(s.dec)).toContain("polyline");
    expect(requestSeries(Array.from({ length: 40 }, (_, i) => ({ decode_tok_s: i + 1 }))).dec).toHaveLength(20);
  });
  it("names a model the way people say it", () => {
    expect(modelName("/models/Qwen4-35B-A3B-NVFP4.basalt")).toBe("Qwen4 35B A3B");
    expect(modelName("Gemma-4-12B-FP8.basalt")).toBe("Gemma 4 12B");
  });
});
