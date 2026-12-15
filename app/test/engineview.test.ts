// @vitest-environment happy-dom
// The Engine page with no model in the config: it says a model is needed and offers no Start that would fail.
import { describe, expect, it, vi } from "vitest";

const routes: Record<string, unknown> = {
  "/m/v1/engine": { active: "v1", previous: null, running: null, keep: 2, switching: false, installed: [{ tag: "v1", python: false }] },
  "/m/v1/engine/doctor": { ok: true, source: "", lines: [] }, "/m/v1/models": { catalog: { models: [] } }, "/m/v1/engine/releases": [],
};
const api = { manager: { request: vi.fn(async (_m: string, p: string) => routes[p.split("?")[0]]), abort: async () => {} }, window: { platform: "linux" }, agent: { request: async () => ({}), onEvent: () => () => {} } };
(globalThis as unknown as { basalt: unknown }).basalt = api;

const { S } = await import("../src/renderer/store");
const { engineView } = await import("../src/renderer/views/engine");
const { bindShell } = await import("../src/renderer/views/view");
const go = vi.fn();
bindShell({ go, toast: () => {} } as never);
const tick = async (): Promise<void> => { for (let i = 0; i < 10; i++) await Promise.resolve(); await new Promise((r) => setTimeout(r, 0)); };

describe("the Engine page with no model", () => {
  it("says the server needs a model, with Open Models and no Start button or error", async () => {
    S.hasModel = false; S.server = { state: "stopped" }; S.frame = null;
    const v = engineView();
    document.body.append(v.el);
    v.mount?.(); await tick();
    const top = v.el.querySelector(".eng-top")!;
    expect(top.textContent).toContain("The server needs a model before it can start.");
    expect(top.textContent).toContain("Add one on the Models page.");
    expect(top.querySelector("[data-srv=start]")).toBeNull();
    expect(top.textContent).not.toMatch(/error|stopped/i);
    top.querySelector<HTMLElement>("[data-go=models]")!.click();
    expect(go).toHaveBeenCalledWith("models");
  });
  it("keeps Start when a model is configured", async () => {
    S.hasModel = true; S.server = { state: "stopped" };
    const v = engineView();
    document.body.append(v.el);
    v.mount?.(); await tick();
    expect(v.el.querySelector(".eng-top [data-srv=start]")).not.toBeNull();
  });
});
