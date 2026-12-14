import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync("static/app.css", "utf8");
const main = readFileSync("src/renderer/main.ts", "utf8");
const rule = (sel: string): string => css.split("\n").find((l) => l.startsWith(sel + " {")) ?? "";

describe("window drag strip", () => {
  it("is the first child of #app, outside every view, so no screen can miss it", () => {
    expect(main).toMatch(/app\.innerHTML = `<div class="dragbar"><\/div><div class="win">`/);
  });
  it("is 52px tall (the top bar) and drags", () => {
    const r = rule(".dragbar");
    expect(r).toContain("height: 52px");
    expect(r).toContain("-webkit-app-region: drag");
    expect(r).toContain("position: fixed");
  });
  it("leaves everything you can click or type in no-drag, and the window controls too", () => {
    const l = css.split("\n").find((x) => x.includes("-webkit-app-region: no-drag") && x.startsWith("button,")) ?? "";
    for (const s of ["button", "a", "input", "select", "textarea", "[role=button]", "[role=menuitem]", ".dlg", ".pm", ".wc"]) expect(l.split(" {")[0].split(/,\s*/)).toContain(s);
  });
  it("is the only drag region besides the panel header: screens do not add their own", () => {
    const rules = css.split("\n").filter((l) => /-webkit-app-region:\s*drag/.test(l)).map((l) => l.split(" {")[0]);
    expect(rules.sort()).toEqual([".dragbar", ".ptop"]);
  });
});
