import { describe, expect, it } from "vitest";
import { hero, midCut, short, size } from "../src/renderer/dom";
import { render, split } from "../src/renderer/markdown";
import { bestHeading, plainLine } from "../src/renderer/salty";

describe("numbers", () => {
  it("gives the hero's decimal point a narrow cell", () => {
    expect(hero("32.7K")).toBe('32<span class="pt">.</span>7K');
    expect(short(32715)).toBe("32.7K");
    expect(short(445.2)).toBe("445");
  });
  it("shows sizes in decimal units, as Hugging Face does", () => {
    expect(size(34384266513)).toBe("34.4 GB");
    expect(size(1.21e12)).toBe("1.21 TB");
  });
  it("cuts a long path in the middle", () => {
    const p = "/home/jay/poc/desktop/mvp/run/manager/basalt_config.json";
    const c = midCut(p, 40);
    expect(c.length).toBe(40);
    expect(c.endsWith("basalt_config.json")).toBe(true);
  });
});

describe("markdown", () => {
  it("shows raw HTML as text and only http links", () => {
    const out = render('<img src=x onerror=alert(1)> [a](javascript:alert(1)) [b](https://x.org)');
    expect(out).not.toContain("<img");
    expect(out).toContain("&lt;img");
    expect(out).not.toContain("javascript:");
    expect(out).toContain('href="https://x.org"');
  });
  it("splits a leading think block from the answer", () => {
    expect(split("", "<think>hmm</think>\n\nYes.")).toEqual({ think: "hmm", body: "Yes.", closed: true });
    expect(split("", "<think>still")).toEqual({ think: "still", body: "", closed: false });
  });
});

describe("Salty book mode", () => {
  it("turns a docs hit into one plain line and finds the matching heading", () => {
    expect(plainLine("...| `kv` | engine | KV storage. More here.")).toBe("kv engine KV storage.");
    const hits = [{ path: "a.md", heading: "Sampling", snippet: "" }, { path: "b.md", heading: "KV cache", snippet: "" }];
    expect(bestHeading("which kv cache format", hits)?.path).toBe("b.md");
    expect(bestHeading("hello", hits)).toBeNull();
  });
});
