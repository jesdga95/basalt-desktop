import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import places from "../src/shared/places.json";

// Salty's prompt names the app's places from shared/places.json; the shell's navigation must offer exactly those
describe("places", () => {
  const shell = readFileSync(path.join(__dirname, "../src/renderer/main.ts"), "utf8");
  it("are the shell's menu pages, its cog and its chat panels, by the same names", () => {
    const nav = new Set([...shell.matchAll(/data-go="(\w+)"/g), ...shell.matchAll(/data-p="(\w+)"/g)].map((m) => m[1]).filter((p) => p !== "salty"));
    nav.add("settings"); // the cog
    expect(new Set(places.filter((p) => p.kind !== "dialog").map((p) => p.id))).toEqual(nav);
    for (const p of places.filter((q) => q.kind !== "dialog")) expect(shell, p.id).toMatch(new RegExp(`place\\("${p.id}"\\)`));
  });
  it("name a dialog by the composer's + menu entry that opens it", () => {
    const menu = readFileSync(path.join(__dirname, "../src/renderer/plusmenu.ts"), "utf8");
    const dialogs = places.filter((p) => p.kind === "dialog");
    expect(dialogs.length).toBeGreaterThan(0);
    for (const p of dialogs) expect(menu).toContain(`id: "${p.id}"`);
  });
});
