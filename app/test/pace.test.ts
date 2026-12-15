// @vitest-environment happy-dom
// Onboarding never moves on by itself: a step that finishes keeps its result on screen with a Continue button, and the
// next screen comes only with the click. And the can-run screen never waits on an empty page.
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { InstallProgress, MachineInfo } from "../src/shared/api";

const box: MachineInfo = { id: "m1", name: "server", kind: "ssh", host: "server.local", port: 7443, fingerprint: "f" } as MachineInfo;
let finishSsh: (m: MachineInfo) => void = () => {};
let finishLan: (m: MachineInfo) => void = () => {};
let report: (p: InstallProgress) => void = () => {};
const api = {
  window: { platform: "darwin" },
  machines: { discover: async () => [] },
  pair: {
    ssh: vi.fn((_t: string, _a: string[], on: (p: InstallProgress) => void) => { report = on; return new Promise<MachineInfo>((r) => { finishSsh = r; }); }),
    lan: vi.fn(() => new Promise<MachineInfo>((r) => { finishLan = r; })),
  },
  manager: { request: vi.fn(), abort: async () => {} },
  agent: { request: async () => ({}), onEvent: () => () => {} },
};
(globalThis as unknown as { basalt: unknown }).basalt = api;

const { S } = await import("../src/renderer/store");
const { machinesView } = await import("../src/renderer/views/machines");
const { firstView } = await import("../src/renderer/views/first");
const { bindShell } = await import("../src/renderer/views/view");
const shell = { go: vi.fn(), toast: vi.fn(), selectMachine: vi.fn(async () => {}), loadMachines: vi.fn(async () => {}) };
bindShell(shell as never);

const flush = async (): Promise<void> => { for (let i = 0; i < 10; i++) await Promise.resolve(); await new Promise((r) => setTimeout(r, 0)); };
const q = <T extends HTMLElement>(root: ParentNode, sel: string): T => root.querySelector<T>(sel)!;
const visible = (el: HTMLElement | null): boolean => !!el && !el.hidden;

beforeEach(() => { vi.clearAllMocks(); document.body.innerHTML = ""; S.machine = null; S.setup = null; });

describe("the SSH install", () => {
  it("stays on its finished steps with a focused Continue, and moves on only when it is clicked", async () => {
    const v = machinesView();
    document.body.append(v.el);
    v.mount?.();
    q(v.el, "[data-obssh]").click();
    q<HTMLInputElement>(v.el, "[data-sshhost]").value = "server.local";
    q<HTMLInputElement>(v.el, "[data-sshhost]").dispatchEvent(new Event("input", { bubbles: true }));
    q(v.el, "[data-install]").click();
    report({ step: "Pair", plan: ["Detect", "Pair"], output: "", done: false } as InstallProgress);
    report({ step: "Detect", output: "Ubuntu 26.04", done: true } as InstallProgress);
    finishSsh(box);
    await flush();
    // the checks and their outputs are still there, the lede says it is done, and nothing navigated or selected
    expect(v.el.querySelectorAll(".step").length).toBeGreaterThanOrEqual(2);
    expect(v.el.querySelector('.step[data-step="Detect"] .out')!.textContent).toBe("Ubuntu 26.04");
    expect([...v.el.querySelectorAll<HTMLElement>(".step")].every((li) => li.dataset.state === "done")).toBe(true);
    expect(q(v.el, "[data-sshlede]").textContent).toBe("Basalt is installed on “server” and paired with this Mac.");
    expect(visible(q(v.el, "[data-sshgo]"))).toBe(true);
    expect(visible(q(v.el, "[data-install]"))).toBe(false);
    expect(document.activeElement).toBe(q(v.el, "[data-sshgo]"));
    await new Promise((r) => setTimeout(r, 50));
    expect(shell.selectMachine).not.toHaveBeenCalled();
    expect(shell.go).not.toHaveBeenCalled();
    q(v.el, "[data-sshgo]").click();
    await flush();
    expect(shell.loadMachines).toHaveBeenCalledTimes(1);
    expect(shell.selectMachine).toHaveBeenCalledWith("m1");
  });
});

describe("pairing with a code", () => {
  it("shows that it paired with a Continue, and selects the machine only on the click", async () => {
    const v = machinesView();
    document.body.append(v.el);
    v.mount?.();
    v.el.querySelector<HTMLElement>("[data-addr]")!.click();
    q<HTMLInputElement>(v.el, "[data-host]").value = "10.0.0.5";
    q<HTMLInputElement>(v.el, "[data-host]").dispatchEvent(new Event("input", { bubbles: true }));
    q(v.el, "[data-addrgo]").click();
    [..."ABCDEFGHJ"].reduce((acc, ch, i) => { if (i % 3 === 0) acc.push(""); acc[acc.length - 1] += ch; return acc; }, [] as string[]).forEach((part, i) => {
      const b = q<HTMLInputElement>(v.el, `[data-code="${i}"]`);
      b.value = part; b.dispatchEvent(new Event("input", { bubbles: true }));
    });
    q(v.el, "[data-pair]").click();
    finishLan({ ...box, kind: "lan" });
    await flush();
    expect(v.el.querySelector("h1")!.textContent).toBe("Paired with “server”.");
    expect(document.activeElement).toBe(q(v.el, "[data-pairgo]"));
    await new Promise((r) => setTimeout(r, 50));
    expect(shell.selectMachine).not.toHaveBeenCalled();
    q(v.el, "[data-pairgo]").click();
    await flush();
    expect(shell.selectMachine).toHaveBeenCalledWith("m1");
  });
});

const machine = {
  os: "linux", os_name: "Ubuntu", arch: "x64", cpu: "Ryzen", cores: 16, ram_mib: 65536, ram_free_mib: 40000,
  disks: [{ mount: "/", free_mib: 900000, total_mib: 1000000 }],
  gpus: [{ index: 0, name: "NVIDIA GeForce RTX 5090", sm: "12.0", vram_mib: 32768, used_mib: 0 }],
  driver: "590.48", cuda: "13.0", problems: [], blockers: [],
};
const setup = { title: "Qwen4 35B A3B", measured: true, model: "qwen4-35b-a3b", source: "", entry: { gpu: "0" }, reasons: {}, fit: "vram", fit_note: "", pack_gib: 20, vram_gib: 21, ram_gib: 0, speed_tps: 247, recommended: true, why: "" };
const catalog = { models: [{ id: "qwen4-35b-a3b", name: "Qwen4 35B A3B", type: "moe", input: ["text"], maxContext: 262144, repo: "basalt/qwen4" }] };

describe("the can-run screen while it loads", () => {
  it("shows the loader and a sentence from the first moment, and updates it as each part answers", async () => {
    const gate: Record<string, (v: unknown) => void> = {};
    const later = (p: string): Promise<unknown> => new Promise((r) => { gate[p] = r; });
    api.manager.request.mockImplementation((_m: string, p: string) => later(p.split("?")[0]));
    S.machine = { id: "1", name: "server", kind: "ssh", host: "h", port: 1, fingerprint: "f" } as never;
    const v = firstView();
    document.body.append(v.el);
    v.mount?.();
    expect(v.el.querySelector(".hl")).not.toBeNull();
    expect(v.el.querySelector("h1")!.textContent).toBe("Reading the machine.");
    expect(v.el.querySelector(".mcard.sk")).not.toBeNull();
    const h1 = v.el.querySelector("h1")!;
    gate["/m/v1/machine"](machine);
    await flush();
    expect(v.el.querySelector("h1")!.textContent).toBe("Finding the fastest model for your RTX 5090.");
    // the same heading element: the loader keeps running, nothing is redrawn
    expect(v.el.querySelector("h1")).toBe(h1);
    gate["/m/v1/recommend"]({ setups: [setup] });
    gate["/m/v1/models"]({ dirs: [{ path: "/m", writable: true }], local: [], catalog, downloading: [], paused: [] });
    gate["/m/v1/engine"]({ active: null, cuda: false });
    gate["/m/v1/setup"]({ state: "idle", lanes: [] });
    await flush();
    expect(v.el.querySelector("h1")!.textContent).toBe("Your RTX 5090 can run Qwen4 at up to 247 tok/s.");
    gate["/m/v1/engine/releases"]([]);
    gate["/m/v1/models/files"]([]);
    v.unmount?.();
  });

  it("asks for everything at once", async () => {
    const asked: string[] = [];
    api.manager.request.mockImplementation((_m: string, p: string) => { asked.push(p.split("?")[0]); return new Promise(() => {}); });
    S.machine = { id: "1", name: "server", kind: "ssh", host: "h", port: 1, fingerprint: "f" } as never;
    const v = firstView();
    document.body.append(v.el);
    v.mount?.();
    await flush();
    expect(asked.sort()).toEqual(["/m/v1/engine", "/m/v1/machine", "/m/v1/models", "/m/v1/recommend", "/m/v1/setup"]);
    v.unmount?.();
  });

  it("names a PC being paired before it has a machine, instead of showing nothing", () => {
    const v = firstView();
    document.body.append(v.el);
    v.mount?.();
    expect(v.el.querySelector("h1")!.textContent).toBe("Setting up this PC.");
    expect(v.el.querySelector(".hl")).not.toBeNull();
    v.unmount?.();
  });
});

describe("the setup progress", () => {
  it("says it is done and waits for Continue, which has focus", async () => {
    api.manager.request.mockImplementation(async (_m: string, p: string) => ({
      "/m/v1/machine": machine, "/m/v1/recommend": { setups: [setup] }, "/m/v1/setup": { state: "idle", lanes: [] },
      "/m/v1/models": { dirs: [{ path: "/m", writable: true }], local: [], catalog, downloading: [], paused: [] },
      "/m/v1/engine": { active: null, cuda: false }, "/m/v1/engine/releases": [], "/m/v1/models/files": [],
    } as Record<string, unknown>)[p.split("?")[0]]);
    S.machine = { id: "1", name: "server", kind: "ssh", host: "h", port: 1, fingerprint: "f" } as never;
    const v = firstView();
    document.body.append(v.el);
    v.mount?.();
    await flush();
    S.setup = { state: "done", step: "load", lanes: [{ id: "e", label: "Engine", detail: "", done: 4, total: 4, state: "done" }] } as never;
    v.update("setup");
    expect(v.el.querySelector("h1")!.textContent).toBe("Basalt is set up on “server”.");
    expect(document.querySelector("#rate")).toBeNull();
    expect(document.activeElement).toBe(q(v.el, "[data-continue]"));
    await new Promise((r) => setTimeout(r, 50));
    expect(v.el.querySelector("#rate")).toBeNull();
    v.unmount?.();
  });
});
