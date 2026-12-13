// First run: what the Manager found on the machine, one recommended setup as the config it writes, and what will be
// installed with sizes. "Install and start" installs the engine, downloads the pack, writes the config and starts.
import { esc, gb, hero, html, ICON, size } from "../dom";
import { req, S } from "../store";
import { act, page, shell, type View } from "./view";

export interface Machine {
  os: string; os_name?: string; arch: string; cpu: string; cores: number; ram_mib: number; ram_free_mib: number;
  disks: { mount: string; free_mib: number; total_mib: number }[];
  gpus: { index: number; name: string; sm: string; vram_mib: number; used_mib: number }[];
  driver?: string | null; cuda?: string | null; cublas?: string | null; problems: string[];
}
export interface Setup { title: string; measured: boolean; model: string; source: string; entry: Record<string, unknown>; reasons: Record<string, string> }
export interface CatalogModel { id: string; name: string; type: string; input: string[]; maxContext: number; repo?: string; guide?: string; expertsInRam?: boolean; maxGpus?: number }
export interface LocalPack { file: string; dir: string; path: string; size: number; model?: string; writable: boolean }
export interface ModelsAnswer { dirs: { path: string; writable: boolean }[]; local: LocalPack[]; catalog: { models: CatalogModel[] }; downloading: string[]; paused: { file: string; done: number }[] }
export interface RemoteFile { file: string; size: number; sha256: string }
interface Release { tag: string; pick?: { name: string; size: number } | null }

export const alias = (id: string): string => id.toLowerCase().split(/[-.]/)[0].replace(/[^a-z0-9]/g, "") || "model";

/** A heading row for the machine's cards and memory, as the first run and the machines page draw it. */
export function machineHeroes(m: Machine): string {
  const cell = (lbl: string, v: string, unit: string, sub: string) => `<div class="hero"><div class="lbl">${esc(lbl)}</div><div class="v" style="font-size:64px">${hero(v)}<small>${esc(unit)}</small></div><div class="sub">${esc(sub)}</div></div>`;
  const disk = m.disks.slice().sort((a, b) => b.free_mib - a.free_mib)[0];
  const none = m.gpus.length ? "" : cell("GPU", "0", "cards", m.problems.find((p) => p.includes("nvidia-smi")) || "no NVIDIA GPU found");
  return none + m.gpus.slice(0, 2).map((g, i) => cell(`GPU ${g.index}`, String(Math.round(g.vram_mib / 1024)), "GB", `${g.name} · sm_${g.sm.replace(".", "")} · ${i ? "peer" : "main card"}`)).join("")
    + cell("Memory", String(Math.round(m.ram_mib / 1024)), "GB", `RAM${disk ? ` · ${disk.mount} with ${gb(disk.free_mib)} free` : ""}`);
}

export function machineFoot(m: Machine, extra = ""): string {
  const disk = m.disks.slice().sort((a, b) => b.free_mib - a.free_mib)[0];
  return `<span>${esc(m.os)}-${esc(m.arch)} · ${esc(m.os_name || m.os)}</span><span>driver <b>${esc(m.driver || "missing")}</b> ${m.driver ? "ok" : ""}</span>`
    + `<span>cuBLAS <b>${esc(m.cuda || "")}</b> ${m.cublas ? "ok" : "missing"}</span>${disk ? `<span>disk <b>${esc(gb(disk.free_mib))}</b> free</span>` : ""}<span class="r">${extra || "Basalt Desktop 0.1.0"}</span>`;
}

export function firstView(): View {
  const el = page("first", `<div class="cards"></div><div class="cols"><div class="rec"></div><div class="plan"></div></div>`);
  let machine: Machine | null = null, setups: Setup[] = [], models: ModelsAnswer | null = null;
  let release: Release | null = null, engineTag: string | null = null, python = false;
  let files: RemoteFile[] = [], text = "", running = false, step = "";
  let pick = 0;

  const setup = (): Setup | undefined => setups[pick];
  const cat = (): CatalogModel | undefined => models?.catalog.models.find((m) => m.id === setup()?.model);
  const local = (): LocalPack | undefined => models?.local.find((l) => l.model === setup()?.model);
  const file = (): RemoteFile | undefined => files.find((f) => /NVFP4\.basalt$/.test(f.file)) || files[0];
  const writable = (): string | undefined => models?.dirs.find((d) => d.writable)?.path;
  const modelPath = (): string => local()?.path || (writable() && file() ? `${writable()}/${file()?.file}` : "");

  async function load(): Promise<void> {
    const [m, r, ms, eng] = await Promise.all([
      req<Machine>("GET", "/m/v1/machine"), req<{ setups: Setup[] }>("GET", "/m/v1/recommend"),
      req<ModelsAnswer>("GET", "/m/v1/models"), req<{ active: string | null; installed: { tag: string; python: boolean }[] }>("GET", "/m/v1/engine"),
    ]);
    machine = m; setups = r.setups; models = ms;
    engineTag = eng.active; python = !!eng.installed.find((i) => i.tag === eng.active)?.python;
    draw();
    const rel = await req<Release[]>("GET", "/m/v1/engine/releases").catch(() => []);
    release = rel.find((x) => x.pick) || null;
    const c = cat();
    if (c?.repo && !local()) files = await req<RemoteFile[]>("GET", `/m/v1/models/files?repo=${encodeURIComponent(c.repo)}`).catch(() => []);
    await propose();
    draw();
  }

  async function propose(): Promise<void> {
    const s = setup();
    if (!s || !modelPath()) { text = ""; return; }
    const r = await req<{ text: string }>("POST", "/m/v1/config/propose", { setup: pick, path: modelPath(), alias: alias(s.model) }).catch(() => null);
    text = r?.text || "";
  }

  function draw(): void {
    if (!machine) { html(el.querySelector(".cards") as HTMLElement, `<div class="sub">Reading the machine...</div>`); return; }
    html(el.querySelector(".cards") as HTMLElement, machineHeroes(machine));
    const s = setup(), c = cat(), l = local();
    const rec = el.querySelector(".rec") as HTMLElement, plan = el.querySelector(".plan") as HTMLElement;
    if (!s && !machine.gpus.length) {
      html(rec, `<div class="lbl">Recommended setup</div><h2>No NVIDIA GPU on this machine</h2><p class="note">Basalt runs on an NVIDIA card. Pair a GPU machine from Machines, or install the NVIDIA driver here and open Basalt Desktop again.</p><div class="act"><button type="button" class="btn q" data-go="machines">Machines</button><button type="button" class="btn q" data-models>Browse models</button></div>`);
    } else if (!s) {
      html(rec, `<div class="lbl">Recommended setup</div><h2>No measured setup fits this machine</h2><p class="note">The Models page lists every Basalt pack; pick one and the config editor shows the entry it adds.</p><div class="act"><button type="button" class="btn q" data-models>Choose a model</button></div>`);
    } else {
      const facts = [c?.type === "moe" ? "MoE" : c?.type || "", (c?.input || []).join(", "), s.entry.kv ? `kv ${s.entry.kv}` : "", s.entry.gpu != null ? `GPU ${s.entry.gpu}` : ""].filter(Boolean).join(" · ");
      html(rec, `<div class="lbl">Recommended setup<span>${s.measured ? "measured on this card class" : "not measured on this card class"}</span></div>`
        + `<h2>${esc(c?.name || s.model)}</h2><div class="sub mono" style="font-size:12px">${esc(facts)}</div>`
        + `<div class="cc" style="margin-top:16px"><div class="cch"><span>basalt_config.json</span><span class="r"><button type="button" class="copy" data-copy title="Copy">${ICON.copy}</button></span></div><pre>${text ? esc(text) : '<span class="c1">Finding the pack file...</span>'}</pre></div>`
        + `<div class="why">${Object.entries(s.entry).map(([k, v]) => `<div><b>${esc(k)} ${esc(String(v))}</b> · ${esc(s.reasons[k] || "")}</div>`).join("")}<div>from docs/${esc(s.source)}</div></div>`
        + `<div class="act"><button type="button" class="btn q" data-models>Choose another model</button>${setups.length > 1 ? `<a class="note" data-next>${setups.length - 1} more setup${setups.length > 2 ? "s" : ""} fit this machine</a>` : ""}</div>`);
    }
    const rows: string[] = [];
    rows.push(row(`Engine ${engineTag || release?.tag || ""}`, engineTag ? "installed" : release?.pick?.name || "no release for this platform", engineTag ? "installed" : release?.pick ? size(release.pick.size) : ""));
    rows.push(row("Python environment", "uv · Python 3.12", engineTag && python ? "ready" : "set up after the engine"));
    rows.push(row(`cuBLAS ${machine.cuda?.split(".")[0] || ""}`, machine.cublas ? `CUDA ${machine.cuda || ""}` : "not found: install the CUDA toolkit", machine.cublas ? "found" : "missing"));
    if (s) rows.push(row(l?.file || file()?.file || c?.name || s.model, l ? l.dir : c?.repo || "", l ? "on disk" : file() ? size(file()!.size) : ""));
    const dl = (!engineTag && release?.pick ? release.pick.size : 0) + (!l && file() ? file()!.size : 0);
    const progress = [...S.jobs.values(), ...S.downloads.values()].filter((j) => j.state === "running" || j.state === "verifying");
    html(plan, `<div class="lbl">Will be installed</div><div class="inst">${rows.join("")}</div>`
      + `<div style="display:flex;align-items:baseline;margin-top:14px"><span class="note">${dl ? "To download, checked against each file's SHA-256" : "Nothing to download"}</span><span class="v" style="font-size:22px;margin-left:auto">${hero((dl / 1e9).toFixed(1))}<small>GB</small></span></div>`
      + `<p class="note" style="margin-top:16px;max-width:460px">Then the engine starts with this file, loads the model and opens Chat. Nothing else runs on this machine.</p>`
      + (progress.length ? `<div class="steps" style="margin-top:16px">${progress.map((j) => `<div>${esc(j.file || j.step || j.id)} ${j.total ? `${Math.floor((j.done / j.total) * 100)}%` : ""}</div><div class="bar4 e"><i style="width:${j.total ? (j.done / j.total) * 100 : 0}%"></i></div>`).join("")}</div>` : "")
      + (step ? `<div class="steps" style="margin-top:12px"><div>${esc(step)}</div></div>` : "")
      + `<div class="act" style="margin-top:auto"><button type="button" class="btn lg" data-go-install ${running || !s || !modelPath() ? "disabled" : ""}>${running ? "Installing..." : "Install and start"}</button><span class="note">The config stays yours to edit</span></div>`);
  }

  const row = (nm: string, fx: string, r: string) => `<div><div><div class="nm">${esc(nm)}</div><div class="fx">${esc(fx)}</div></div><div class="r">${esc(r)}</div></div>`;

  /** Resolves when the stream reports `id` done; rejects when it fails. */
  function until(kind: "jobs" | "downloads", id: string): Promise<void> {
    return new Promise((resolve, reject) => {
      const t = setInterval(() => {
        const j = S[kind].get(id);
        if (j?.state === "done") { clearInterval(t); resolve(); }
        if (j?.state === "failed") { clearInterval(t); reject(new Error(j.error || `${id} failed`)); }
      }, 500);
    });
  }

  async function install(): Promise<void> {
    const s = setup();
    if (!s || running) return;
    running = true; draw();
    await act(async () => {
      if (!engineTag && release) {
        step = `Installing the engine ${release.tag}`; draw();
        await req("POST", "/m/v1/engine/install", { tag: release.tag });
        await until("jobs", `engine-${release.tag}`);
        engineTag = release.tag;
      }
      if (!local() && file() && cat()?.repo) {
        step = `Downloading ${file()!.file}`; draw();
        const { id } = await req<{ id: string }>("POST", "/m/v1/models/download", { repo: cat()!.repo, file: file()!.file });
        await until("downloads", id);
      }
      step = "Writing basalt_config.json"; draw();
      await propose();
      await req("PUT", "/m/v1/config", { text });
      step = "Starting the engine"; draw();
      await req("POST", "/m/v1/server/start");
      await shell.refreshServer();
      shell.go("chat");
    });
    running = false; step = ""; draw();
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-models]")) shell.go("models");
    if (t.closest("[data-copy]")) void navigator.clipboard.writeText(text);
    if (t.closest("[data-next]")) { pick = (pick + 1) % setups.length; void propose().then(draw); draw(); }
    if (t.closest("[data-go-install]")) void install();
  });
  void act(load);
  return {
    el,
    update: (why) => { if (why === "job" || why === "download") draw(); },
    foot: () => (machine ? machineFoot(machine) : null),
  };
}
