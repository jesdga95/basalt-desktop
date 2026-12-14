import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

// every confirmation and every inline form goes through the one dialog (src/renderer/dialog.ts), except the agent's
// approvals: those are cards docked above the composer (convo.ts), with Deny's reason asked in the card
const files = (dir: string): string[] => readdirSync(dir).flatMap((f) => {
  const p = path.join(dir, f);
  return statSync(p).isDirectory() ? files(p) : /\.ts$/.test(p) ? [p] : [];
});

describe("confirmations", () => {
  const src = files(path.join(__dirname, "../src/renderer")).map((f) => [f, readFileSync(f, "utf8")] as const);
  it("never use the browser's confirm, alert or prompt", () => {
    for (const [f, text] of src) expect(text, f).not.toMatch(/\b(window\.)?(confirm|alert|prompt)\s*\(/);
  });
  it("never ask inline: no armed buttons, second clicks or yes/no rows", () => {
    for (const [f, text] of src) expect(text, f).not.toMatch(/data-arm\b|data-yes\b|data-armed|Are you sure|again to|data-switch-yes|data-decide/);
  });
  it("edits a setting that is one number, choice or switch in its row, never in a dialog", () => {
    const settings = src.find(([f]) => f.endsWith(`${path.sep}settings.ts`))?.[1] ?? "";
    expect(settings).not.toMatch(/formDialog/);
    expect(settings).toMatch(/numberRow\(/);
    expect(settings).toMatch(/switchRow\(/);
  });
  it("asks the agent's approvals in the docked card only, never in the dialog", () => {
    const convo = src.find(([f]) => f.endsWith(`${path.sep}convo.ts`))?.[1] ?? "";
    expect(convo).toMatch(/class="dock"/);
    expect(convo).not.toMatch(/confirmDialog/);
    for (const [f, text] of src) if (!f.endsWith(`${path.sep}convo.ts`)) expect(text, f).not.toMatch(/data-allow\b/);
  });
});
