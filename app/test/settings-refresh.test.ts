// @vitest-environment happy-dom
import { it, expect, vi } from "vitest";

let config = '{"version":2,"models":[]}';
let hardwareCalls = 0;
let delay = false;
let resolveStorage: ((value: null) => void) | undefined;
const request = vi.fn(async (_method: string, url: string) => {
  const answers: Record<string, unknown> = {
    "/m/v1/config": { text: config, path: "config.json", schema: false, valid: true, problems: [] },
    "/m/v1/config/check": { valid: true, problems: [], diff: "" },
    "/m/v1/config/history": [],
    "/m/v1/settings": { model_dirs: [], engine_keep: 3, engine_wrapper: [], port: 7443, engine_port: 18080, lan: false, name: "test" },
    "/m/v1/devices": [], "/m/v1/engine": { active: "v0.8.0" },
    "/m/v1/machine": null, "/m/v1/models": { local: [] }, "/m/v1/share": null,
  };
  if (url === "/m/v1/storage") {
    hardwareCalls++;
    if (delay) return new Promise<null>((resolve) => { resolveStorage = resolve; });
    return null;
  }
  return answers[url];
});
(globalThis as unknown as { basalt: unknown }).basalt = {
  manager: { request }, window: { platform: "win32" }, agent: { request: async () => ({}) },
};
const { S } = await import("../src/renderer/store");
S.machine = { name: "local", kind: "local", id: "1" } as never;
const { bindShell } = await import("../src/renderer/views/view");
bindShell({ toast: console.warn, go: () => {} } as never);
const { settingsView } = await import("../src/renderer/views/settings");
const tick = async () => { await new Promise((resolve) => setTimeout(resolve, 0)); };

it("reloads clean config after an external change", async () => {
  const view = settingsView();
  document.body.append(view.el);
  view.mount?.();
  try {
    await tick();
    const value = () => view.el.querySelector("textarea")?.value;
    expect(value()).toBe(config);
    config = '{"version":2,"models":[],"engine":{"idle-sleep":60}}';
    view.update?.("config");
    await tick();
    expect(value()).toBe(config);
  } finally { view.unmount?.(); }
});

it("stops polling when a pending storage request finishes after unmount", async () => {
  vi.useFakeTimers();
  delay = true;
  hardwareCalls = 0;
  const view = settingsView();
  document.body.append(view.el);
  try {
    view.mount?.();
    await vi.advanceTimersByTimeAsync(1);
    expect(hardwareCalls).toBe(1);
    view.unmount?.();
    delay = false;
    resolveStorage?.(null);
    await vi.advanceTimersByTimeAsync(2300);
    expect(hardwareCalls).toBe(1);
  } finally { view.unmount?.(); vi.useRealTimers(); }
});
