import { describe, expect, it } from "vitest";
import { addPack, applyEntry, modelEntry } from "../src/renderer/entry";
import { render } from "../src/renderer/markdown";
import { SALTY_PROMPT } from "../src/renderer/salty";

const config = `// the running file
{
  "models": [
    { "alias": "qwen4", "model": "/m/Qwen4-NVFP4.basalt", "kv": "int8", "max-context": 262144 }
  ]
}`;

describe("model entries", () => {
  it("knows a model entry from other JSON", () => {
    expect(modelEntry(`{"alias": "qwen4", "kv": "nvfp4"}`)).toEqual({ alias: "qwen4", kv: "nvfp4" });
    expect(modelEntry(`{"models": [{"alias": "qwen4", "kv": "nvfp4"}]}`)).toEqual({ alias: "qwen4", kv: "nvfp4" });
    // what Salty suggested before the prompt named the format: keyed by alias, not an entry
    expect(modelEntry(`{"qwen4": {"max-context": 1048576, "kv": "nvfp4"}}`)).toBeNull();
    expect(modelEntry(`{"models": [{"alias": "a"}, {"alias": "b"}]}`)).toBeNull();
    expect(modelEntry("print('basalt')")).toBeNull();
  });

  it("applies an entry by alias, keeping the other keys and models", () => {
    const out = JSON.parse(applyEntry(config, { alias: "qwen4", "max-context": 1048576, kv: "nvfp4" }));
    expect(out.models).toEqual([{ alias: "qwen4", model: "/m/Qwen4-NVFP4.basalt", kv: "nvfp4", "max-context": 1048576 }]);
    expect(JSON.parse(applyEntry(config, { alias: "qwen4", kv: null })).models[0]).not.toHaveProperty("kv");
  });

  it("adds a new alias only with a model file", () => {
    expect(JSON.parse(applyEntry(config, { alias: "small", model: "/m/s.basalt" })).models).toHaveLength(2);
    expect(() => applyEntry(config, { alias: "small", kv: "int8" })).toThrow(/no model "small"/);
  });

  it("adds a pack once", () => {
    const once = addPack(config, { model: "/m/s.basalt", alias: "s" });
    expect(JSON.parse(addPack(once, { model: "/m/s.basalt", alias: "s" })).models).toHaveLength(2);
  });

  it("offers the config diff on entry code blocks only", () => {
    expect(render('```json\n{"alias": "qwen4", "kv": "nvfp4"}\n```')).toContain("data-entry");
    expect(render('```json\n{"qwen4": {"kv": "nvfp4"}}\n```')).not.toContain("data-entry");
  });

  it("asks Salty for entries in the config's own format", () => {
    expect(SALTY_PROMPT).toContain('"models" array');
    expect(SALTY_PROMPT).toContain('"alias"');
  });
});
