import { describe, expect, it } from "vitest";
import { checkJson, highlight, pointerLine } from "../src/renderer/jsoncode";

describe("config syntax", () => {
  it("passes valid JSON with whole-line comments and maps pointers to lines", () => {
    const t = '{\n  // the models\n  "models": [\n    {"alias": "q", "kv": "int8"}\n  ]\n}\n';
    const r = checkJson(t);
    expect(r.error).toBeNull();
    expect(pointerLine(t, r.at, "/models/0/kv")).toBe(4);
    expect(pointerLine(t, r.at, "/models/0/missing")).toBe(4);
  });
  it("names the line and a short reason", () => {
    expect(checkJson('{\n  "a": 1\n  "b": 2\n}').error).toMatchObject({ line: 3, message: "Missing comma" });
    expect(checkJson('{\n  "a": 1,\n}').error).toMatchObject({ line: 3, message: "Trailing comma before }" });
    expect(checkJson('{\n  "a": "x\n}').error).toMatchObject({ line: 2, message: "This string is not closed" });
    expect(checkJson('{"a": ').error?.message).toBe("The file ends too early");
    expect(checkJson('{"a": tru}').error?.message).toMatch(/Expected a value/);
  });
  it("highlights keys, strings and numbers and underlines the error", () => {
    const h = highlight('{"a": "b", "n": 2}', 7);
    expect(h).toContain('<span class="k">&quot;a&quot;</span>');
    expect(h).toContain('<span class="n">2</span>');
    expect(h).toContain('<u class="synerr">b</u>');
  });
});
