import { describe, expect, it } from "vitest";
import { kvChoices, modelRow } from "../src/renderer/kv";

const row = (kv?: object, status = "loaded") => ({ id: "qwen4", status: { value: status }, ...(kv ? { kv } : {}) });
const labels = (r: ReturnType<typeof kvChoices>) => r.options.map((o) => o.label);

describe("KV choices", () => {
  it("put Default first, named for the engine's default, then the supported formats", () => {
    const c = kvChoices(row({ supported: ["fp16", "int8", "nvfp4"], default: "fp16", experimental: ["nvfp4"] }), "");
    expect(labels(c)).toEqual(["Default (fp16)", "fp16", "int8", "nvfp4"]);
    expect(c.options.map((o) => o.value)).toEqual(["", "fp16", "int8", "nvfp4"]);
    expect(c.hidden).toBe(false);
  });
  it("note only the experimental formats", () => {
    const c = kvChoices(row({ supported: ["fp16", "k8v5"], default: "fp16", experimental: ["k8v5"] }), "");
    expect(c.options.filter((o) => o.note).map((o) => o.value)).toEqual(["k8v5"]);
    expect(c.options.find((o) => o.value === "k8v5")?.note).toBe("Experimental");
  });
  it("keep a configured format the engine no longer lists", () => {
    expect(labels(kvChoices(row({ supported: ["fp16"], default: "fp16" }), "int4"))).toEqual(["Default (fp16)", "fp16", "int4"]);
  });
  it("show the configured value and Default when the row has no kv field and is not checked", () => {
    expect(labels(kvChoices(null, "int8"))).toEqual(["Default", "int8"]);
    expect(kvChoices(row(undefined, "starting"), "")).toEqual({ options: [{ value: "", label: "Default" }], hidden: false });
  });
  it("hide the control for a checked row with no kv field, unless the config sets one", () => {
    expect(kvChoices(row(), "").hidden).toBe(true);
    expect(kvChoices(row(), "int8")).toEqual({ options: [{ value: "", label: "Default" }, { value: "int8", label: "int8" }], hidden: false });
  });
  it("find a row by its alias, any case", () => {
    expect(modelRow({ models: [row()] }, "Qwen4")?.id).toBe("qwen4");
    expect(modelRow(null, "qwen4")).toBeNull();
  });
});
