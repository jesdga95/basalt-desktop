import { describe, expect, it } from "vitest";
import { inlineCss, resolveRel } from "../src/renderer/htmlpreview";

describe("the HTML preview's references", () => {
  it("resolves only files inside the folder", () => {
    expect(resolveRel("site", "style.css")).toBe("site/style.css");
    expect(resolveRel("site", "./img/a.png?v=2#x")).toBe("site/img/a.png");
    expect(resolveRel("site/sub", "../logo.svg")).toBe("site/logo.svg");
    expect(resolveRel("", "a%20b.png")).toBe("a b.png");
    expect(resolveRel("site", "../../etc/passwd")).toBeNull();
    expect(resolveRel("", "../x.css")).toBeNull();
    expect(resolveRel("site", "/etc/passwd")).toBeNull();
    expect(resolveRel("site", "https://example.com/a.css")).toBeNull();
    expect(resolveRel("site", "//example.com/a.css")).toBeNull();
    expect(resolveRel("site", "data:image/png;base64,AA")).toBeNull();
  });
  it("inlines a stylesheet's images from the folder and leaves URLs alone", async () => {
    const read = { text: async () => "", dataUrl: async (p: string) => `data:x;${p}` };
    const css = await inlineCss('a{background:url("bg.png")} b{background:url(https://x.test/y.png)}', "site/css/s.css", read);
    expect(css).toContain('url("data:x;site/css/bg.png")');
    expect(css).toContain("url(https://x.test/y.png)");
  });
});
