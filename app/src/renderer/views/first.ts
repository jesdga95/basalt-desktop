// First run: what this machine can run, one button that sets it all up, and one honest progress view while the
// Manager fetches the engine, NVIDIA's cuBLAS and the model at the same time, then loads it. A check that fails gets
// its fix in place of the button.
import { esc, gb, hero, html, size } from "../dom";
import { api, req, S, type SetupState } from "../store";
import { act, page, shell, type View } from "./view";

export interface Machine {
  os: string; os_name?: string; arch: string; cpu: string; cores: number; ram_mib: number; ram_free_mib: number;
  disks: { mount: string; free_mib: number; total_mib: number }[];
  gpus: { index: number; name: string; sm: string; vram_mib: number; used_mib: number }[];
  driver?: string | null; cuda?: string | null; problems: string[]; blockers?: string[];
}
export interface Setup {
  title: string; measured: boolean; model: string; source: string; entry: Record<string, unknown>; reasons: Record<string, string>;
  /** vram: all on the card; ram: the experts that do not fit stay in RAM; no: does not fit this machine. */
  fit: "vram" | "ram" | "no"; fit_note: string; pack_gib: number; vram_gib: number; ram_gib: number;
  /** Conservative tokens a second from the community runs for this card; null when there are no runs. */
  speed_tps: number | null; recommended: boolean; why: string;
}
export interface CatalogModel { id: string; name: string; type: string; input: string[]; maxContext: number; repo?: string; guide?: string; expertsInRam?: boolean; maxGpus?: number }
export interface LocalPack { file: string; dir: string; path: string; size: number; model?: string; writable: boolean }
export interface ModelsAnswer { dirs: { path: string; writable: boolean }[]; local: LocalPack[]; catalog: { models: CatalogModel[] }; downloading: string[]; paused: { file: string; done: number }[] }
export interface RemoteFile { file: string; size: number; sha256: string; revision?: string }
interface Release { tag: string; pick?: { name: string; size: number } | null }

/** The pack of a model among a repo's files, as the Manager picks it: names that start with the id, NVFP4 first. */
export function pickFile(files: RemoteFile[], model: string): RemoteFile | undefined {
  const id = model.toLowerCase();
  const mine = files.filter((f) => f.file.toLowerCase().startsWith(id));
  const pool = mine.length ? mine : files;
  return pool.find((f) => /nvfp4/i.test(f.file)) || pool[0];
}

export const alias = (id: string): string => id.toLowerCase().split(/[-.]/)[0].replace(/[^a-z0-9]/g, "") || "model";

/** cuBLAS from NVIDIA's redistributables, as the Manager pins it: the archive size for each platform. */
const CUDA_BYTES: Record<string, number> = { "linux-x64": 838_952_932, "linux-arm64": 1_084_803_912, "windows-x64": 403_672_823 };

/** A smoothed download rate, so the time left does not jump with every burst. */
export class Rate {
  private last: { t: number; done: number } | null = null;
  bps = 0;
  push(done: number, t: number): void {
    if (!this.last) { this.last = { t, done }; return; }
    if (t - this.last.t < 900) return;
    const now = Math.max(0, done - this.last.done) / ((t - this.last.t) / 1000);
    this.bps = this.bps ? this.bps * 0.8 + now * 0.2 : now;
    this.last = { t, done };
  }
}

/** "About 4 min left", rounded the way a person would say it. */
export function timeLeft(seconds: number): string {
  if (!isFinite(seconds) || seconds <= 0) return "";
  if (seconds < 60) return `About ${Math.max(5, Math.round(seconds / 5) * 5)} s left`;
  if (seconds < 3600) return `About ${Math.round(seconds / 60)} min left`;
  const h = Math.floor(seconds / 3600);
  return `About ${h} h ${Math.round((seconds - h * 3600) / 60)} min left`;
}

/** A heading row for the machine's cards and memory, as the machines page draws it. */
export function machineHeroes(m: Machine): string {
  const cell = (lbl: string, v: string, unit: string, sub: string) => `<div class="hero"><div class="lbl">${esc(lbl)}</div><div class="v" style="font-size:64px">${hero(v)}<small>${esc(unit)}</small></div><div class="sub">${esc(sub)}</div></div>`;
  const disk = m.disks.slice().sort((a, b) => b.free_mib - a.free_mib)[0];
  const none = m.gpus.length ? "" : cell("GPU", "0", "cards", m.problems.find((p) => p.includes("nvidia-smi")) || "no NVIDIA GPU found");
  return none + m.gpus.slice(0, 2).map((g, i) => cell(`GPU ${g.index}`, String(Math.round(g.vram_mib / 1024)), "GB", `${g.name} · sm_${g.sm.replace(".", "")} · ${i ? "peer" : "main card"}`)).join("")
    + cell("Memory", String(Math.round(m.ram_mib / 1024)), "GB", `RAM${disk ? ` · ${disk.mount} with ${gb(disk.free_mib)} free` : ""}`);
}

export function machineFoot(m: Machine, extra = ""): string {
  const disk = m.disks.slice().sort((a, b) => b.free_mib - a.free_mib)[0];
  return `<span>${esc(m.os)}-${esc(m.arch)} · ${esc(m.os_name || m.os)}</span><span>driver <b>${esc(m.driver || "missing")}</b></span>`
    + `${disk ? `<span>disk <b>${esc(gb(disk.free_mib))}</b> free</span>` : ""}<span class="r">${extra || "Basalt Desktop 0.1.0"}</span>`;
}

/** The free bytes where `path` lives, from the machine's disks (the longest mount that holds it). */
export function freeAt(m: Machine, path: string): number | null {
  const d = m.disks.filter((x) => path.startsWith(x.mount)).sort((a, b) => b.mount.length - a.mount.length)[0];
  return d ? d.free_mib * 1048576 : null;
}

const STEP: Record<string, string> = { config: "Writing the config", start: "Starting the engine", load: "Loading the model into the GPU", ready: "Ready" };
const shortCard = (name: string): string => name.replace(/^NVIDIA (GeForce )?/, "");

export function firstView(): View {
  const el = page("first ob");
  let machine: Machine | null = null, setups: Setup[] = [], models: ModelsAnswer | null = null;
  let release: Release | null = null, engineTag: string | null = null, cudaReady = false;
  let files: RemoteFile[] = [], loaded = false, starting = false, pick = 0, others = false;
  const rate = new Rate();
  let timer: ReturnType<typeof setInterval> | null = null;

  const setup = (): Setup | undefined => setups[pick];
  const catOf = (id: string): CatalogModel | undefined => models?.catalog.models.find((m) => m.id === id);
  const where = (): string => (S.machine && S.machine.kind !== "local" ? S.machine.name : "this PC");
  const cat = (): CatalogModel | undefined => catOf(setup()?.model || "");
  const local = (): LocalPack | undefined => models?.local.find((l) => l.model === setup()?.model);
  const file = (): RemoteFile | undefined => pickFile(files, setup()?.model || "");
  const writableDir = (): string | undefined => models?.dirs.find((d) => d.writable)?.path;
  const card = (): string => {
    const g = machine?.gpus.find((x) => String(x.index) === String(setup()?.entry.gpu ?? "").split(",")[0]) || machine?.gpus[0];
    return g ? shortCard(g.name) : "GPU";
  };

  async function load(): Promise<void> {
    const [m, r, ms, eng, st] = await Promise.all([
      req<Machine>("GET", "/m/v1/machine"), req<{ setups: Setup[] }>("GET", "/m/v1/recommend"),
      req<ModelsAnswer>("GET", "/m/v1/models"), req<{ active: string | null; cuda?: boolean }>("GET", "/m/v1/engine"),
      req<SetupState>("GET", "/m/v1/setup"),
    ]);
    machine = m; setups = r.setups; models = ms; engineTag = eng.active; cudaReady = !!eng.cuda;
    if (st.state !== "idle") S.setup = st;
    draw();
    const [rel] = await Promise.all([
      engineTag ? Promise.resolve([] as Release[]) : req<Release[]>("GET", "/m/v1/engine/releases").catch(() => [] as Release[]),
      fetchFiles(),
    ]);
    release = rel.find((x) => x.pick) || null; loaded = true;
    draw();
  }

  /** The pack files of the chosen model's repo (several models can share one repo). */
  async function fetchFiles(): Promise<void> {
    const repo = cat()?.repo;
    files = repo && !local() ? await req<RemoteFile[]>("GET", `/m/v1/models/files?repo=${encodeURIComponent(repo)}`).catch(() => [] as RemoteFile[]) : [];
  }

  /** What one click downloads, in bytes. */
  function toFetch(): number {
    const plat = `${machine?.os}-${machine?.arch}`;
    const f = file();
    const have = models?.paused.find((p) => p.file === f?.file)?.done || 0;
    return (engineTag ? 0 : release?.pick?.size || 0) + (cudaReady ? 0 : CUDA_BYTES[plat] || 0) + (local() || !f ? 0 : f.size - have);
  }

  const fix = (h: string, p: string, kv: string[][], actions: string): string =>
    `<div class="obfix"><h2>${esc(h)}</h2><p>${esc(p)}</p>${kv.length ? `<div class="kv">${kv.map(([k, v]) => `<span>${esc(k)}</span><span>${esc(v)}</span>`).join("")}</div>` : ""}<div class="act">${actions}</div></div>`;

  /** The fix for the first check that fails, or "" when this PC can go ahead. */
  function blockers(): string {
    const m = machine!;
    const bl = m.blockers || [];
    if (!m.gpus.length) {
      return fix("This PC has no NVIDIA GPU", "Basalt runs on NVIDIA cards. Drive a PC or server that has one from here: on your network, or over SSH.",
        [], `<button type="button" class="btn" data-remote>Use a GPU on another machine</button>`);
    }
    const driver = bl.find((b) => b.startsWith("driver"));
    if (driver) {
      const loops = driver.includes("loops");
      const need = loops ? "615.71.09 or newer" : m.os === "linux" ? "580.95.05 or newer" : m.arch === "arm64" ? "R616 branch or newer" : "R580 branch or newer";
      return fix(loops ? "This driver makes every reply loop" : "The NVIDIA driver is older than Basalt needs",
        (loops ? "Linux 615 drivers before 615.71.09 repeat themselves endlessly." : "Basalt is built with CUDA 13, which needs a newer driver.")
          + " Update it, then come back: this page checks again by itself.",
        [["Found", m.driver || "none"], ["Needed", need], ["Card", card()]],
        `<button type="button" class="btn" data-open-url="https://www.nvidia.com/en-us/drivers/">Get the driver from nvidia.com</button><button type="button" class="btn q" data-recheck>Check again</button>`);
    }
    if (bl.length) return fix("Basalt cannot run on this PC yet", bl.join(". ") + ".", [], `<button type="button" class="btn q" data-recheck>Check again</button><a class="ql" data-remote>Use a GPU on another machine</a>`);
    const where = writableDir();
    const free = where ? freeAt(m, where) : null;
    const need = toFetch() + (CUDA_BYTES[`${m.os}-${m.arch}`] || 0) + (1 << 30);
    if (loaded && free !== null && need > free) {
      return fix("Not enough disk for the model", `The model goes to ${where}. Free some space there, or pick a smaller model.`,
        [["Free", size(free)], ["Needed", size(need)]], `<button type="button" class="btn q" data-recheck>Check again</button><a class="ql" data-models>Other models</a>`);
    }
    return "";
  }

  function welcome(): string {
    const m = machine!, s = setup(), c = cat();
    const eyebrow = `${where() === "this PC" ? "This PC" : where()} · ${m.gpus.map((g) => `${shortCard(g.name)} · ${Math.round(g.vram_mib / 1024)} GB`).join(" · ") || "no NVIDIA GPU"} · ${Math.round(m.ram_mib / 1024)} GB RAM`;
    const stop = blockers();
    if (stop || !s) {
      return `<div class="eyebrow">${esc(eyebrow)}</div><h1>${stop ? "One thing first." : "No measured setup for this card."}</h1>`
        + (stop || fix("Pick a model by hand", "Basalt's docs have no measured setup for this card yet. The Models page lists every pack with its size.", [], `<button type="button" class="btn" data-allpacks>Choose a model</button>`));
    }
    const name = c?.name || s.model;
    const bytes = toFetch();
    const own = s.recommended ? "" : `<p class="why">You picked this one from Other models: ${esc(s.fit_note)}.</p>`;
    const fit = s.fit === "ram" ? "experts that do not fit stay in RAM" : `fits on the ${card()}`;
    const ctx = Number(s.entry["max-context"] || c?.maxContext || 0);
    const facts = [c?.type === "moe" ? "MoE" : c?.type || "", (c?.input || []).join(", "), ctx ? `${Math.round(ctx / 1024)}K context` : "", fit].filter(Boolean).join(" · ");
    const check = (k: string, v: string, ok = true) => `<div>${esc(k)}<span class="${ok ? "ok" : ""}">${esc(v)}</span></div>`;
    const disk = writableDir() ? freeAt(m, writableDir()!) : null;
    const short = alias(s.model) === "qwen4" ? "Qwen4" : name;
    return `<div class="eyebrow">${esc(eyebrow)}</div>`
      + `<h1>Your ${esc(card())} can run<br><em>${esc(name)}</em>${s.speed_tps ? ` at up to ${s.speed_tps} tok/s` : ""}.</h1>`
      + `<p class="lede">One click gets the engine, NVIDIA's CUDA libraries and the model, all at once, each file checked against its hash. Then you are chatting.</p>`
      + (s.recommended && s.why ? `<p class="why">${esc(s.why)}</p>` : own)
      + `<div class="obcard"><div><div class="mname">${esc(name)}</div><div class="msub">${esc(facts)}</div>`
      + `<div class="big"><div><div class="v">${loaded ? (bytes / 1e9).toFixed(1) : "..."}<small>GB</small></div><div class="l">${!bytes && loaded ? "nothing to download" : models?.paused.some((p) => p.file === file()?.file) ? "left to download, picking up where it stopped" : "to download"}</div></div>`
      + `${local() ? `<div><div class="v">ready</div><div class="l">${esc(local()!.file)} is on disk</div></div>` : ""}</div></div>`
      + `<div class="checks">${check("NVIDIA driver", m.driver ? `${m.driver} ok` : "missing", !!m.driver)}`
      + check("CUDA libraries", cudaReady ? "ready" : "fetched from NVIDIA", cudaReady)
      + (disk !== null ? check("Disk", `${size(disk)} free`) : "")
      + check("Engine", engineTag ? `${engineTag} installed` : release?.pick ? `${release.tag} · ${size(release.pick.size)}` : "...", !!engineTag)
      + `<div class="q">Your config stays a plain file you can edit.</div></div></div>`
      + `<div class="go"><button type="button" class="btn xl" data-setup ${loaded && !starting ? "" : "disabled"}>${starting ? "Starting..." : `Get ${esc(short)} and start`}<kbd>Enter</kbd></button>`
      + `<span class="quiet">${!local() && S.machine?.kind === "local" ? `<a data-have>I already have the model file</a>` : ""}<a data-models>Other models</a><a data-remote>${where() === "this PC" ? "Use a GPU on another machine" : "Use another machine"}</a></span></div>`;
  }

  /** Every model this machine's card could run, with how it fits: on the card, experts in RAM, or not at all. */
  function othersPanel(): string {
    const rows = setups.map((s, i) => {
      const c = catOf(s.model), peer = s.title.includes("peer expert tier");
      const name = peer ? `${c?.name || s.model} with a second card` : c?.name || s.model;
      const facts = [c?.type === "moe" ? "MoE" : c?.type || "", s.recommended ? "recommended" : ""].filter(Boolean).join(" · ");
      const needs = s.fit === "no" ? "" : `about ${s.vram_gib} GB on the card${s.fit === "ram" ? `, ${s.ram_gib} GB of RAM` : ""}`;
      return `<div class="orow${s.fit === "no" ? " no" : ""}"><div><div class="nm">${esc(name)}</div><div class="fx">${esc(facts)}</div></div>`
        + `<div class="fit">${esc(s.fit_note)}${needs ? `<div class="fx">${esc(needs)}</div>` : ""}</div>`
        + `<div class="spd">${s.speed_tps ? `up to ${s.speed_tps} tok/s` : ""}</div><div class="sz">${s.pack_gib ? esc(size(s.pack_gib * 1073741824)) : ""}</div>`
        + `<div>${s.fit === "no" ? "" : `<button type="button" class="btn${s.recommended ? "" : " q"}" data-get="${i}">Get</button>`}</div></div>`;
    }).join("");
    return `<div class="eyebrow">Other models for ${esc(where() === "this PC" ? "this PC" : where())}</div><h1>Every model, with how it fits here.</h1>`
      + `<p class="lede">Sizes are what you download.</p>`
      + `<div class="orows">${rows || `<div class="note">No model is listed for this card.</div>`}</div>`
      + `<div class="go"><span class="quiet"><a data-back>Back</a><a data-allpacks>All packs and quants</a></span></div>`;
  }

  function progress(st: SetupState): string {
    const total = st.lanes.reduce((a, l) => a + l.total, 0), done = st.lanes.reduce((a, l) => a + l.done, 0);
    rate.push(done, Date.now());
    const fetching = st.step === "fetch" || !st.step;
    // fetching is most of the wait; the last few percent are the config, the start and the load
    const pct = st.state === "done" ? 100 : fetching ? (total ? Math.floor((done / total) * 95) : 0) : st.step === "load" ? 98 : 96;
    const left = fetching && rate.bps > 0 ? timeLeft((total - done) / rate.bps) : "";
    const line = st.state === "failed" ? "" : fetching && total && done >= total ? "Unpacking and setting up the engine" : fetching
      ? [left, total ? `${(done / 1e9).toFixed(1)} of ${(total / 1e9).toFixed(1)} GB` : "", rate.bps ? `${Math.round(rate.bps / 1e6)} MB/s` : "Connecting"].filter(Boolean).join(" · ")
      : STEP[st.step || ""] || "";
    const lane = (label: string, detail: string, d: number, t: number, state: string, right: string): string =>
      `<div class="lane ${state}"><div class="t"><b>${esc(label)}</b><span>${esc(right)}</span></div>${detail ? `<div class="s">${esc(detail)}</div>` : ""}<div class="bar"><i style="width:${t ? Math.min(100, (d / t) * 100) : 0}%"></i></div></div>`;
    const amount = (d: number, t: number): string => (t > 5e8 ? `${(d / 1e9).toFixed(1)} / ${(t / 1e9).toFixed(1)} GB` : `${size(d)} / ${size(t)}`);
    const lanes = st.lanes.map((l) => lane(l.label, l.detail, l.done, l.total, l.state,
      l.state === "done" ? "ready" : l.step === "python" ? "Python environment" : l.step === "unpack" ? "unpacking" : amount(l.done, l.total))).join("");
    const loading = st.step === "load" || st.step === "start" || st.step === "config";
    return `<div class="eyebrow">Setting up ${esc(st.model || "the model")} on ${esc(where())}</div>`
      + `<div class="pct">${pct}<small>%</small></div><div class="eta">${esc(line)}</div>`
      + (st.state === "failed" ? `<div class="obfix"><h2>The setup stopped</h2><p>${esc(st.error || "")}</p><div class="act"><button type="button" class="btn" data-setup>Try again</button><span class="quiet">Finished pieces are kept, and downloads resume where they stopped.</span></div></div>` : "")
      + `<div class="lanes">${lanes}${lane(`Load into the ${card()}`, "", st.state === "done" ? 1 : 0, 1, st.state === "done" ? "done" : loading ? "" : "wait", st.state === "done" ? "ready" : loading ? STEP[st.step!].toLowerCase() : "next")}</div>`
      + `<p class="quiet" style="margin-top:30px">${S.machine?.kind === "local" ? "If you close Basalt, the downloads pick up where they stopped next time." : `This runs on ${esc(S.machine?.name ?? "the machine")}: you can close Basalt and it carries on.`}</p>`;
  }

  function draw(): void {
    if (!machine) { html(el, `<div class="obin"><div class="eyebrow">Reading the machine...</div></div>`); return; }
    const st = S.setup;
    const busy = !!st && (st.state === "running" || st.state === "failed");
    html(el, `<div class="contour"></div><div class="obin">${busy ? progress(st!) : others ? othersPanel() : welcome()}</div>`);
  }

  async function begin(): Promise<void> {
    if (starting) return;
    starting = true; draw();
    await act(async () => {
      S.setup = await req<SetupState>("POST", "/m/v1/setup", { setup: pick });
      shell.salty();
    });
    starting = false; draw();
  }

  const onKey = (e: KeyboardEvent): void => {
    if (e.key === "Enter" && !(e.target as HTMLElement).closest("textarea, input") && el.querySelector("[data-setup]:not([disabled])")) void begin();
  };
  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-models]")) { others = true; draw(); }
    if (t.closest("[data-back]")) { others = false; draw(); }
    if (t.closest("[data-allpacks]")) shell.go("models");
    if (t.closest("[data-remote]")) shell.go("machines", "remote");
    const get = t.closest<HTMLElement>("[data-get]");
    if (get) {
      pick = Number(get.dataset.get); others = false;
      void act(async () => { await fetchFiles(); await begin(); });
    }
    if (t.closest("[data-setup]")) void begin();
    if (t.closest("[data-recheck]")) void act(load);
    if (t.closest("[data-have]")) {
      // a folder that already holds the pack is added read-only, so the pack is used where it is
      void act(async () => {
        const dir = await api.pickFolder();
        if (!dir) return;
        await req("PATCH", "/m/v1/settings", { model_dir: dir });
        await load();
        if (!local()) shell.toast(`No ${cat()?.name || "model"} pack in ${dir}.`);
      });
    }
    const u = t.closest<HTMLElement>("[data-open-url]");
    if (u) window.open(u.dataset.openUrl, "_blank");
  });
  return {
    el,
    mount: () => {
      void act(load);
      document.addEventListener("keydown", onKey);
      // a failed check reads the machine again by itself, so an updated driver shows without a click
      timer = setInterval(() => { if (machine && !S.setup && blockers()) void load().catch(() => {}); }, 5000);
    },
    unmount: () => { if (timer) clearInterval(timer); document.removeEventListener("keydown", onKey); },
    update: (why) => {
      if (why !== "setup") return;
      if (S.setup?.state === "done") { shell.go("chat"); return; }
      draw();
    },
    foot: () => (machine ? machineFoot(machine) : null),
  };
}
