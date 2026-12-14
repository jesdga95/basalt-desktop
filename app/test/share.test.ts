import { describe, expect, it } from "vitest";
import { parseWhole } from "../src/renderer/inline";
import { mask, maskedSnippet, PORT_SPEC, snippets, urls } from "../src/renderer/share";

describe("sharing the API", () => {
  it("builds the OpenAI and Anthropic base URLs", () => {
    expect(urls("192.168.1.40", 8080)).toEqual({ openai: "http://192.168.1.40:8080/v1", anthropic: "http://192.168.1.40:8080" });
  });

  it("accepts ports from 1024 to 65535 only", () => {
    for (const good of ["8080", "1024", "65535"]) expect(parseWhole(good, PORT_SPEC).ok).toBe(true);
    for (const bad of ["", "1023", "65536", "80a", "8080.5", "-1"]) expect(parseWhole(bad, PORT_SPEC)).toEqual({ ok: false, message: "From 1024 to 65535" });
  });

  it("masks a key by length without showing a character of it", () => {
    expect(mask("abcd")).toBe("••••");
    expect(mask("a".repeat(64))).toHaveLength(32);
  });

  it("fills the snippets with the real address, port and key, and masks them for the view", () => {
    const key = "k3y".repeat(10);
    const [claude, py, webui] = snippets("10.0.0.7", 18391, key, "qwen4");
    expect(claude.text).toBe(`ANTHROPIC_BASE_URL=http://10.0.0.7:18391 ANTHROPIC_API_KEY=${key} claude`);
    expect(py.text).toContain(`base_url="http://10.0.0.7:18391/v1", api_key="${key}"`);
    expect(py.text).toContain('model="qwen4"');
    expect(webui.text).toBe(`URL: http://10.0.0.7:18391/v1\nKey: ${key}`);
    for (const s of [claude, py, webui]) {
      expect(maskedSnippet(s.text, key)).not.toContain(key);
      expect(maskedSnippet(s.text, key)).toContain(mask(key));
    }
  });

  it("puts a placeholder key only where the client needs one when none is required", () => {
    const [cc, sdk, webui] = snippets("10.0.0.7", 8080, undefined, "m");
    expect(cc.text).toContain("ANTHROPIC_API_KEY=none");
    expect(sdk.text).toContain('api_key="none"');
    expect(webui.text).toBe("URL: http://10.0.0.7:8080/v1");
  });
});
