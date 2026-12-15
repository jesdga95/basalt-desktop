// @vitest-environment happy-dom
// The first-run screens as the real view draws them, with a fake Manager behind window.basalt.
import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";

const machine = {
  os: "linux", os_name: "Ubuntu", arch: "x64", cpu: "Ryzen", cores: 16, ram_mib: 65536, ram_free_mib: 40000,
  disks: [{ mount: "/", free_mib: 900000, total_mib: 1000000 }],
  gpus: [{ index: 0, name: "NVIDIA GeForce RTX 5090", sm: "12.0", vram_mib: 32768, used_mib: 0 }],
  driver: "590.48", cuda: "13.0", problems: [], blockers: [],
};
const setup = { title: "Qwen4 35B A3B", measured: true, model: "qwen4-35b-a3b", source: "", entry: { gpu: "0" }, reasons: {}, fit: "vram", fit_note: "", pack_gib: 20, vram_gib: 21, ram_gib: 0, speed_tps: 247, recommended: true, why: "" };
const catalog = { models: [{ id: "qwen4-35b-a3b", name: "Qwen4 35B A3B", type: "moe", input: ["text", "image", "video"], maxContext: 262144, repo: "basalt/qwen4" }] };

let routes: Record<string, unknown>;
const api = { manager: { request: vi.fn(async (_m: string, p: string, _b?: unknown) => routes[p.split("?")[0]]), abort: async () => {} }, window: { platform: "darwin" }, agent: { request: async () => ({}), onEvent: () => () => {} } };
(globalThis as unknown as { basalt: unknown }).basalt = api;

const { S } = await import("../src/renderer/store");
const { firstView } = await import("../src/renderer/views/first");
const { bindShell } = await import("../src/renderer/views/view");
const go = vi.fn();
bindShell({ go, toast: () => {} } as never);

const tick = async (): Promise<void> => { for (let i = 0; i < 10; i++) await Promise.resolve(); await new Promise((r) => setTimeout(r, 0)); };
async function open(name: string, kind: "local" | "ssh" = "ssh", m = machine, setups: unknown[] = [setup]) {
  routes = {
    "/m/v1/machine": m, "/m/v1/recommend": { setups }, "/m/v1/setup": { state: "idle", lanes: [] },
    "/m/v1/models": { dirs: [{ path: "/models", writable: true }], local: [], catalog, downloading: [], paused: [] },
    "/m/v1/engine": { active: null, cuda: false }, "/m/v1/engine/releases": [{ tag: "v1", pick: { name: "engine", size: 400e6 } }],
    "/m/v1/models/files": [{ file: "qwen4-35b-a3b-nvfp4.bpk", size: 20e9, sha256: "x" }],
  };
  S.machine = { id: "1", name, kind, host: "h", port: 1, fingerprint: "f" } as never;
  S.setup = null;
  document.body.innerHTML = "";
  const v = firstView();
  document.body.append(v.el);
  v.mount?.();
  await tick();
  return v;
}
const text = (el: Element, sel: string): string => el.querySelector(sel)?.textContent ?? "";

beforeEach(() => { vi.useRealTimers(); });

describe("the can-run screen", () => {
  it("names the card, never the machine's name, in the headline and the lede", async () => {
    for (const name of ["server", "jay-box", "Mac mini"]) {
      const v = await open(name);
      expect(text(v.el, "h1")).toBe("Your RTX 5090 can run Qwen4 at up to 247 tok/s.");
      const lede = text(v.el, ".lede");
      expect(lede).toMatch(/^The fastest model that fits your RTX 5090\./);
      expect(lede).not.toContain(name);
      expect(v.el.textContent).not.toContain(name);
      v.unmount?.();
    }
  });

  it("draws the model card as its own class, not the folder picker's, with the title and the facts in one column", async () => {
    const v = await open("server");
    expect(v.el.querySelector(".pick")).toBeNull();
    const card = v.el.querySelector(".mcard")!;
    expect([...card.children].map((c) => c.className)).toEqual(["mtext", "size"]);
    expect([...card.querySelector(".mtext")!.children].map((c) => c.tagName)).toEqual(["H2", "P"]);
    expect(text(card, "h2")).toBe("Qwen4 35B A3B");
    expect(text(card, "p")).toBe("Text, images and video · 256K context");
    expect(text(card, ".size")).toBe("21.2 GBto download");
    expect(card.textContent).not.toMatch(/fits on/);
    v.unmount?.();
  });

  it("says experts in RAM on the card when they do not fit", async () => {
    setup.fit = "ram";
    const r = await open("server");
    expect(text(r.el, ".mcard p")).toContain("experts in RAM");
    r.unmount?.();
    setup.fit = "vram";
  });

  it("names a machine in quotes where a sentence needs it", async () => {
    const v = await open("server");
    S.setup = { state: "running", step: "fetch", lanes: [{ id: "engine", label: "Engine", detail: "", done: 1, total: 4, state: "running" }] };
    v.update("setup");
    expect(text(v.el, "h1")).toBe("Setting up “server”.");
    v.unmount?.();
  });

  it("has no NVIDIA GPU as one sentence for a machine of any name", async () => {
    const v = await open("jay-box", "ssh", { ...machine, gpus: [] });
    expect(text(v.el, "h1")).toBe("“jay-box” has no NVIDIA GPU.");
    v.unmount?.();
    const l = await open("x", "local", { ...machine, gpus: [] });
    expect(text(l.el, "h1")).toBe("This PC has no NVIDIA GPU.");
    l.unmount?.();
  });
});

describe("the can-run screen's fade", () => {
  it("fades in once; redrawn when the model's files arrive it keeps still", async () => {
    let release!: () => void;
    const late = new Promise<void>((r) => { release = r; });
    const plain = api.manager.request.getMockImplementation()!;
    api.manager.request.mockImplementation(async (m: string, p: string) => {
      if (p.startsWith("/m/v1/models/files")) await late;
      return plain(m, p);
    });
    const v = await open("server");
    const first = v.el.querySelector(".screen")!;
    expect(first.classList.contains("still")).toBe(false);
    release();
    await tick();
    const again = v.el.querySelector(".screen")!;
    expect(again).not.toBe(first);
    expect(again.classList.contains("still")).toBe(true);
    api.manager.request.mockImplementation(plain);
    v.unmount?.();
  });
});

describe("the setup progress", () => {
  const lane = (id: string, done: number, total: number, state = "running") => ({ id, label: id === "cuda" ? "CUDA 13 libraries" : id, detail: "", done, total, state });

  it("is drawn once and each part updates in its own row: same nodes, focus and scroll kept", async () => {
    const v = await open("server");
    S.setup = { state: "running", step: "fetch", lanes: [lane("Engine", 0.1e9, 0.4e9), lane("cuda", 0, 0.8e9), lane("Qwen4", 1e9, 20e9)] };
    v.update("setup");
    const section = v.el.querySelector("[data-progress]")!;
    const rows = [...v.el.querySelectorAll(".part")];
    expect(rows.length).toBe(4);
    const btn = document.createElement("input");
    v.el.append(btn);
    btn.focus();
    const seen: MutationRecord[] = [];
    new MutationObserver((m) => seen.push(...m)).observe(v.el.querySelector("[data-progress]")!, { childList: true, subtree: true, attributes: false });

    S.setup = { state: "running", step: "fetch", lanes: [lane("Engine", 0.3e9, 0.4e9), lane("cuda", 0.2e9, 0.8e9), lane("Qwen4", 2e9, 20e9)] };
    v.update("setup");
    expect(v.el.querySelector("[data-progress]")).toBe(section);
    expect([...v.el.querySelectorAll(".part")]).toEqual(rows);
    expect(text(rows[0], ".rt")).toBe("0.30 of 0.40 GB");
    expect((rows[0].querySelector(".track i") as HTMLElement).style.width).toBe("75%");
    expect(text(rows[1], ".pl")).toBe("NVIDIA CUDA 13 libraries");
    expect(document.activeElement).toBe(btn);
    // only text changed: no row, label or bar was replaced
    expect(seen.every((m) => m.type === "characterData")).toBe(true);

    // a part finishing, the load starting: the loader appears in its row once, then stays the same node
    S.setup = { state: "running", step: "load", lanes: [lane("Engine", 0.4e9, 0.4e9, "done"), lane("cuda", 0.8e9, 0.8e9, "done"), lane("Qwen4", 20e9, 20e9, "done")] };
    v.update("setup");
    const loader = rows[3].querySelector(".hl");
    expect(loader).not.toBeNull();
    expect(rows[0].className).toBe("part done");
    S.setup = { ...S.setup, step: "start" };
    v.update("setup");
    expect(rows[3].querySelector(".hl")).toBe(loader);
    expect([...v.el.querySelectorAll(".part")]).toEqual(rows);

    // done: Continue appears under the parts, in the foot, and takes focus
    S.setup = { ...S.setup, state: "done" };
    v.update("setup");
    expect([...v.el.querySelectorAll(".part")]).toEqual(rows);
    expect(v.el.querySelector(".foot [data-continue]")).not.toBeNull();
    expect(document.activeElement).toBe(v.el.querySelector("[data-continue]"));
    v.unmount?.();
  });

  it("distinguishes verification from a removed file", async () => {
    const v = await open("server");
    S.setup = { state: "running", step: "fetch", lanes: [lane("Qwen", 10, 10, "verifying")] };
    v.update("setup");
    expect(text(v.el, ".part .rt")).toBe("Verifying");
    S.setup = { state: "failed", step: "fetch", lanes: [{ ...lane("Qwen", 0, 10, "failed"), damaged: true }] };
    v.update("setup");
    expect(text(v.el, ".part .rt")).toBe("Removed");
    expect(text(v.el, ".foot .note")).toContain("download again");
    v.unmount?.();
  });

  it("shows a failed setup's error and Try again in the foot without redrawing the parts", async () => {
    const v = await open("server");
    S.setup = { state: "running", step: "fetch", lanes: [lane("Engine", 1, 4)] };
    v.update("setup");
    const rows = [...v.el.querySelectorAll(".part")];
    S.setup = { state: "failed", step: "fetch", error: "The disk is full.", lanes: [lane("Engine", 1, 4, "failed")] };
    v.update("setup");
    expect([...v.el.querySelectorAll(".part")]).toEqual(rows);
    expect(text(v.el, ".foot .err")).toBe("The disk is full.");
    expect(v.el.querySelector(".foot [data-setup]")).not.toBeNull();
    v.unmount?.();
  });
});

describe("the first-run styles", () => {
  const css = readFileSync("src/renderer/onboarding.css", "utf8");
  const first = readFileSync("src/renderer/views/first.ts", "utf8");
  it("keeps the model card off the chat picker's class, which centres and indents", () => {
    expect(first).not.toMatch(/class="pick/);
    expect(css).toMatch(/\.onb \.mcard \{[^}]*text-align: left/);
  });
  it("caps the headline at two lines of a normal window: at most 44px, scaled to the window", () => {
    const h1 = /\.onb h1 \{[^}]*font: 700 clamp\((\d+)px, min\(([\d.]+)vw, ([\d.]+)vh\), (\d+)px\)/.exec(css)!;
    expect(Number(h1[4])).toBeLessThanOrEqual(44);
    expect(Number(h1[1])).toBeGreaterThanOrEqual(26);
  });
});

describe("the full list inside onboarding", () => {
  const other = { ...setup, title: "Gemma 4 12B", model: "gemma-4-12b", fit: "vram", speed_tps: 120, recommended: false, pack_gib: 8 };
  const big = { ...setup, title: "Big", model: "big-1t", fit: "no", fit_note: "needs a card of about 96 GB; the RTX 5090 has 32", speed_tps: null, recommended: false, pack_gib: 500 };
  const cat2 = { models: [...catalog.models, { id: "gemma-4-12b", name: "Gemma 4 12B", type: "dense", input: ["text"], maxContext: 131072, repo: "basalt/gemma" }, { id: "big-1t", name: "Big 1T", type: "moe", input: ["text"], maxContext: 1024, repo: "basalt/big" }] };
  const posts = (): unknown[] => api.manager.request.mock.calls.filter((c) => c[0] === "POST" && String(c[1]).startsWith("/m/v1/setup")).map((c) => c[2]);
  async function openAll() {
    const v = await open("server", "ssh", machine, [setup, other, big]);
    (routes["/m/v1/models"] as { catalog: unknown }).catalog = cat2;
    v.unmount?.();
    const w = firstView(); document.body.innerHTML = ""; document.body.append(w.el); w.mount?.(); await tick();
    return w;
  }
  const click = async (v: { el: Element }, sel: string) => { (v.el.querySelector(sel) as HTMLElement).click(); await tick(); };

  it("is one list: the models that fit, then the ones that do not, dimmed with the reason; Back returns to the can-run screen", async () => {
    go.mockClear();
    const v = await openAll();
    await click(v, "[data-models]");
    expect(go).not.toHaveBeenCalled();
    expect(text(v.el, "h1")).toBe("Choose a model.");
    expect(v.el.querySelector("[data-allpacks]")).toBeNull();
    const rows = [...v.el.querySelectorAll(".row")];
    expect(rows.length).toBe(3);
    expect(rows[2].classList.contains("off")).toBe(true);
    expect(rows[2].textContent).toContain("Does not fit");
    await click(v, "[data-back]");
    expect(v.el.querySelector("[data-setup]")).not.toBeNull();
    v.unmount?.();
  });

  it("picking a non-recommended pack shows its can-run screen; only its button starts the setup, in onboarding", async () => {
    go.mockClear(); api.manager.request.mockClear();
    const v = await openAll();
    await click(v, "[data-models]");
    await click(v, '[data-get="1"]');
    await tick();
    expect(posts()).toEqual([]);
    expect(text(v.el, ".lede")).not.toMatch(/^The fastest model/);
    const start = v.el.querySelector<HTMLButtonElement>("[data-setup]")!;
    expect(start.textContent).toMatch(/^Get .+ and start$/);
    expect(start.textContent).not.toContain("Qwen4");
    await click(v, "[data-setup]");
    await tick();
    expect(posts()).toEqual([{ setup: 1 }]);
    expect(go).not.toHaveBeenCalled();
    v.unmount?.();
  });

  it("a pack that does not fit says so and starts nothing", async () => {
    go.mockClear(); api.manager.request.mockClear();
    const v = await openAll();
    await click(v, "[data-models]");
    await click(v, '[data-get="2"]');
    expect(text(v.el, ".err")).toContain("does not fit");
    expect(posts()).toEqual([]);
    expect(go).not.toHaveBeenCalled();
    v.unmount?.();
  });

  it("with no model that fits, See the models opens the list in onboarding", async () => {
    go.mockClear();
    const v = await open("server", "ssh", machine, [big]);
    await click(v, "[data-models]");
    expect(go).not.toHaveBeenCalled();
    expect(text(v.el, "h1")).toBe("Choose a model.");
    expect(v.el.querySelector(".row.off")).not.toBeNull();
    v.unmount?.();
  });

  it("no first-run link goes to a main page before the setup finishes", () => {
    const src = readFileSync("src/renderer/views/first.ts", "utf8");
    const dest = [...src.matchAll(/shell\.go\(([^)]*)\)/g)].map((m) => m[1]);
    expect(dest).toEqual(['"machines", "remote"', '"models"', '"chat"']);
  });
});

describe("setting up without a model", () => {
  const posts = (): unknown[] => api.manager.request.mock.calls.filter((c) => c[0] === "POST" && String(c[1]).startsWith("/m/v1/setup")).map((c) => c[2]);
  const lane = (id: string, label: string, detail: string, done: number, total: number, state: string) => ({ id, label, detail, done, total, state });

  it("has a quiet link beside Choose another model, and in the model list; it asks for the engine only, with no setup index", async () => {
    const v = await open("server");
    expect(text(v.el, "[data-nomodel]")).toBe("Set up without a model");
    expect(v.el.querySelector(".actions [data-models] + [data-nomodel]")).not.toBeNull();
    api.manager.request.mockClear();
    (v.el.querySelector("[data-nomodel]") as HTMLElement).click();
    await tick();
    expect(posts()).toEqual([{ engine_only: true }]);
    v.unmount?.();
    const l = await open("server");
    (l.el.querySelector("[data-models]") as HTMLElement).click();
    await tick();
    expect(l.el.querySelector(".links [data-nomodel]")).not.toBeNull();
    l.unmount?.();
  });

  it("says Set up without a model whether or not packs are on the machine, so it does not imply they are used", async () => {
    const v = await open("server");
    (routes["/m/v1/models"] as { local: unknown[] }).local = [{ file: "x.bpk", dir: "/models", path: "/models/x.bpk", size: 1, writable: true }];
    v.unmount?.();
    const w = firstView(); document.body.innerHTML = ""; document.body.append(w.el); w.mount?.(); await tick();
    expect(text(w.el, "[data-nomodel]")).toBe("Set up without a model");
    w.unmount?.();
  });

  it("shows no model row and no load row, finishes on Continue and leaves for the Models page only on the click", async () => {
    go.mockClear();
    const v = await open("server");
    S.setup = { state: "running", step: "fetch", engine_only: true, lanes: [lane("engine-v1", "Engine v1", "engine", 0.1e9, 0.4e9, "running"), lane("cuda", "CUDA 13 libraries", "", 0, 0.8e9, "running")] };
    v.update("setup");
    expect([...v.el.querySelectorAll(".part .pl")].map((n) => n.textContent)).toEqual(["Engine v1", "NVIDIA CUDA 13 libraries"]);
    expect(v.el.textContent).not.toMatch(/Load into/);
    S.setup = { ...S.setup, state: "done", step: "ready", lanes: S.setup.lanes.map((l) => ({ ...l, state: "done", done: l.total })) };
    v.update("setup");
    expect(text(v.el, "h1")).toBe("The engine is ready on “server”.");
    expect(text(v.el, ".lede")).toContain("Models page");
    expect(go).not.toHaveBeenCalled();
    (v.el.querySelector("[data-continue]") as HTMLElement).click();
    await tick();
    expect(go).toHaveBeenCalledTimes(1);
    expect(go).toHaveBeenCalledWith("models");
    expect(v.el.querySelector("#rate")).toBeNull();
    v.unmount?.();
  });

  it("says when the engine and libraries were already installed", async () => {
    const v = await open("server");
    S.setup = { state: "done", step: "ready", engine_only: true, already: true, lanes: [lane("engine-v1", "Engine v1", "Already installed", 0, 0, "done"), lane("cuda", "CUDA libraries", "Already installed", 0, 0, "done")] };
    v.update("setup");
    expect([...v.el.querySelectorAll(".part .rt")].map((n) => n.textContent)).toEqual(["Already installed", "Already installed"]);
    expect(text(v.el, ".lede")).toMatch(/already installed, so nothing was downloaded/);
    v.unmount?.();
  });
});
