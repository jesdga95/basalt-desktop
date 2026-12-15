// First run, after a PC with a GPU is chosen: the welcome with the one model it recommends (or the list of every model),
// the setup progress while the Manager fetches the engine, NVIDIA's cuBLAS and the model at the same time and loads
// it, and the Ready screen with the speed measured on a real answer. A check that fails replaces the lede with one
// plain sentence and its fix. The styles are in onboarding.css.
import { esc, gb, hero, hexLoad, html, size } from "../dom";
import { api, loadedModel, req, S, type SetupState } from "../store";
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
export interface CatalogModel { id: string; name: string; type: string; input: string[]; maxContext: number; repo?: string; guide?: string; expertsInRam?: boolean; maxGpus?: number; }
export interface LocalPack { file: string; dir: string; path: string; size: number; model?: string; writable: boolean; name?: string }
export interface ModelsAnswer { dirs: { path: string; writable: boolean }[]; local: LocalPack[]; catalog: { models: CatalogModel[] }; downloading: string[]; paused: { file: string; done: number }[] }
export interface RemoteFile { file: string; size: number; sha256: string; revision?: string }
interface Release { tag: string; pick?: { name: string; size: number } | null }

/** The pack of a model among a repo's files, as the Manager picks it: names that start with the id, NVFP4 first. */
export function pickFile(files: RemoteFile[], model: string): RemoteFile | undefined {
  const id = model.toLowerCase();
  const name = (f: RemoteFile) => f.file.split("/").at(-1)!.toLowerCase();
  const mine = files.filter((f) => name(f).startsWith(id));
  const pool = mine.length ? mine : files;
  return pool.find((f) => /nvfp4/i.test(name(f))) || pool[0];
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
  const none = m.gpus.length ? "" : cell("GPU", "0", "cards", m.problems.find((p) => p.includes("nvidia-smi")) || "No NVIDIA GPU found");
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

const shortCard = (name: string): string => name.replace(/^NVIDIA (GeForce )?/, "").replace(/ (Workstation Edition|Blackwell)\b/g, "");
/** "Text, images and video". */
export const inputs = (input: string[]): string => {
  const w = input.map((i) => (i === "text" ? "Text" : i === "image" ? "images" : i === "video" ? "video" : i === "audio" ? "audio" : i));
  return w.length > 1 ? `${w.slice(0, -1).join(", ")} and ${w.at(-1)}` : w.join("");
};
/** A part's progress as the prototype writes it: "0.64 of 0.84 GB" below a gigabyte, one decimal above. */
export const partText = (done: number, total: number): string => {
  const d = total < 1e9 ? 2 : 1;
  return `${(done / 1e9).toFixed(d)} of ${(total / 1e9).toFixed(d)} GB`;
};

/** The fixed prompt of the demo, and the cap on its answer. */
export const DEMO_ASK = "Explain why basalt forms hexagonal columns, in two short sentences.";

/**
 * The decode speed of one streamed answer: tokens after the first, over the time from the first token to the last,
 * so the wait for the prompt is not in it. Null until there is a measurable stretch.
 */
export function decodeRate(tokens: number, firstAt: number | null, lastAt: number): number | null {
  if (firstAt === null || tokens < 2 || lastAt <= firstAt) return null;
  return (tokens - 1) / ((lastAt - firstAt) / 1000);
}

export function firstView(): View {
  const el = page("first onb");
  let machine: Machine | null = null, setups: Setup[] = [], models: ModelsAnswer | null = null;
  let release: Release | null = null, engineTag: string | null = null, cudaReady = false;
  let files: RemoteFile[] = [], loaded = false, starting = false, pick = 0;
  let stage: "welcome" | "models" | "ready" = "welcome";
  let nofit = "";
  let readyName = "";
  let timer: ReturnType<typeof setInterval> | null = null;
  // the Ready demo
  let unsub: (() => void) | null = null, demoChat = "", demoOn = false, demoText = "", demoRate = 0, demoErr = "";

  const setup = (): Setup | undefined => setups[pick];
  const catOf = (id: string): CatalogModel | undefined => models?.catalog.models.find((m) => m.id === id);
  const remote = (): boolean => !!S.machine && S.machine.kind !== "local";
  /** The machine in a sentence, whatever its name is: "this PC", or the name in quotes so a hostname such as server reads as one. */
  const where = (): string => (remote() ? `\u201c${S.machine!.name}\u201d` : "this PC");
  const cat = (): CatalogModel | undefined => catOf(setup()?.model || "");
  const local = (): LocalPack | undefined => models?.local.find((l) => l.model === setup()?.model);
  const file = (): RemoteFile | undefined => pickFile(files, setup()?.model || "");
  const writableDir = (): string | undefined => models?.dirs.find((d) => d.writable)?.path;
  const card = (): string => {
    const g = machine?.gpus.find((x) => String(x.index) === String(setup()?.entry.gpu ?? "").split(",")[0]) || machine?.gpus[0];
    return g ? shortCard(g.name) : "GPU";
  };

  /** What the screen is waiting for, said in a sentence while it loads. */
  let note = "Reading the machine.";
  let basics = false;

  async function load(quiet = false): Promise<void> {
    if (!quiet) { note = "Reading the machine."; basics = false; draw(); }
    // every call starts at once; the sentence moves on as the machine answers, then the screen fills when the rest has
    const [m, r, ms, eng, st] = await Promise.all([
      req<Machine>("GET", "/m/v1/machine").then((x) => { machine = x; if (!basics) { note = `Finding the fastest model for your ${card()}.`; draw(); } return x; }),
      req<{ setups: Setup[] }>("GET", "/m/v1/recommend"),
      req<ModelsAnswer>("GET", "/m/v1/models"), req<{ active: string | null; cuda?: boolean }>("GET", "/m/v1/engine"),
      req<SetupState>("GET", "/m/v1/setup"),
    ]);
    machine = m; setups = r.setups; models = ms; engineTag = eng.active; cudaReady = !!eng.cuda;
    if (st.state !== "idle") S.setup = st;
    basics = true;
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

  interface Block { title: string; text: string; primary: string; quiet: string }
  /** The first check that fails, as a headline, one plain sentence and its fix; null when this PC can go ahead. */
  function blocker(): Block | null {
    const m = machine!;
    const bl = m.blockers || [];
    const recheck = `<button type="button" class="quiet" data-recheck>Check again</button>`;
    if (!m.gpus.length) {
      return { title: `${remote() ? `${where()} has` : "This PC has"} no NVIDIA GPU.`, text: "Basalt runs on NVIDIA GPUs. Connect to a PC that has one.",
        primary: `<button type="button" class="btn primary" data-remote>Connect to another PC</button>`, quiet: "" };
    }
    const driver = bl.find((b) => b.startsWith("Driver"));
    if (driver) {
      const loops = driver.includes("loops");
      const need = loops ? "615.71.09 or newer" : m.os === "linux" ? "580.95.05 or newer" : m.arch === "arm64" ? "R616 branch or newer" : "R580 branch or newer";
      return { title: loops ? "This NVIDIA driver makes every reply loop." : "The NVIDIA driver is too old.",
        text: `${remote() ? `${where()} has` : "This PC has"} driver ${m.driver || "none"} and Basalt needs ${need}. Update it and this page checks again by itself.`,
        primary: `<button type="button" class="btn primary" data-open-url="https://www.nvidia.com/en-us/drivers/">Get the driver from nvidia.com</button>`, quiet: recheck };
    }
    if (bl.length) return { title: `Basalt cannot run on ${where()} yet.`, text: `${bl.join(". ")}.`, primary: `<button type="button" class="btn primary" data-recheck>Check again</button>`, quiet: "" };
    const dir = writableDir();
    const free = dir ? freeAt(m, dir) : null;
    const need = toFetch() + (CUDA_BYTES[`${m.os}-${m.arch}`] || 0) + (1 << 30);
    if (loaded && free !== null && need > free) {
      return { title: "There is not enough disk space.", text: `The model goes to ${dir}, which has ${size(free)} free and needs ${size(need)}. Free some space, or choose a smaller model.`,
        primary: `<button type="button" class="btn primary" data-recheck>Check again</button>`, quiet: `<button type="button" class="quiet" data-models>Choose another model</button>` };
    }
    return null;
  }

  function welcome(): string {
    const s = setup(), c = cat();
    const stop = blocker();
    if (stop) return `<section class="screen"><h1>${esc(stop.title)}</h1><p class="lede">${esc(stop.text)}</p><div class="actions">${stop.primary}${stop.quiet}</div></section>`;
    if (!s) {
      return `<section class="screen"><h1>No measured model fits ${esc(where())} yet.</h1><p class="lede">The list says what each model needs. Another PC with a bigger card can run them for this one.</p>`
        + `<div class="actions"><button type="button" class="btn primary" data-primary data-models>See the models</button><button type="button" class="quiet" data-remote>Connect to another PC</button></div></section>`;
    }
    const name = c?.name || s.model;
    const short = alias(s.model) === "qwen4" ? "Qwen4" : name;
    const bytes = toFetch();
    const ctx = Number(s.entry["max-context"] || c?.maxContext || 0);
    // the headline and the lede already say it fits the card; the card only adds what is unusual
    const facts = [inputs(c?.input || []), ctx ? `${Math.round(ctx / 1024)}K context` : "", s.fit === "ram" ? "experts in RAM" : ""].filter(Boolean).join(" · ");
    const there = local()
      ? `${short} is already downloaded, so one click gets the engine and NVIDIA's libraries, each file checked.`
      : `${pick === 0 ? "The fastest model that fits" : `${short} fits`} your ${card()}. One click gets the engine, NVIDIA's libraries and the model, each file checked.`;
    const have = loaded && !bytes;
    const dl = !loaded ? "..." : bytes ? (bytes / 1e9).toFixed(1) + " GB" : "Already downloaded";
    return `<section class="screen"><h1>Your ${esc(card())} can run ${esc(short)}${s.speed_tps ? ` at up to ${s.speed_tps} tok/s` : ""}.</h1>`
      + `<p class="lede">${esc(there)}</p>`
      + `<div class="mcard"><div class="mtext"><h2>${esc(name)}</h2><p>${esc(facts)}</p></div><div class="size"><b>${esc(dl)}</b>${have ? "" : "to download"}</div></div>`
      + `<div class="actions"><button type="button" class="btn primary" data-primary data-setup ${loaded && !starting ? "" : "disabled"}>${starting ? `${hexLoad(13)}Starting` : `Get ${esc(short)} and start`}</button>`
      + `<button type="button" class="quiet" data-models>Choose another model</button>${noModelLink()}</div></section>`;
  }

  /** The way past the model: the engine and NVIDIA's libraries only. */
  function noModelLink(): string {
    return `<button type="button" class="quiet" data-nomodel ${loaded && !starting ? "" : "disabled"}>Set up without a model</button>`;
  }

  /** Every model Basalt measures for this card, fastest first; a row opens that model's can-run screen. The models that
   * do not fit follow, dimmed with the reason, and a click on one says so instead. */
  function modelList(): string {
    const order = setups.map((s, i) => ({ s, i }))
      .sort((a, b) => Number(a.s.fit === "no") - Number(b.s.fit === "no") || (b.s.speed_tps ?? -1) - (a.s.speed_tps ?? -1) || Number(b.s.recommended) - Number(a.s.recommended));
    const rows = order.map(({ s, i }) => {
      const c = catOf(s.model), peer = s.title.includes("peer expert tier");
      const name = peer ? `${c?.name || s.model} with a second card` : c?.name || s.model;
      const no = s.fit === "no";
      const fx = no ? `Does not fit: ${s.fit_note}` : [s.speed_tps ? `up to ${s.speed_tps} tok/s` : "", s.pack_gib ? size(s.pack_gib * 1073741824) : "", s.fit === "ram" ? "experts in RAM" : ""].filter(Boolean).join(" \u00b7 ");
      return `<button type="button" class="row${no ? " off" : ""}" data-get="${i}"><div><b>${esc(name)}</b><span>${esc(fx)}</span></div><div class="go">${no ? "" : "\u2192"}</div></button>`;
    }).join("");
    const wide = order.length > 4;
    const links = `<button type="button" class="quiet" data-back>Back</button>${noModelLink()}`;
    return `<section class="screen${wide ? " wide" : ""}"><h1>Choose a model.</h1><p class="lede">Fastest first, the ones that do not fit at the end. Pick one to start; you can download more models any time later.</p>`
      + `<div class="rows${wide ? " two" : ""}">${rows || `<p class="note">No model is listed for this card.</p>`}</div>`
      + (nofit ? `<p class="err">${esc(nofit)}</p>` : "")
      + `<div class="links">${links}</div></section>`;
  }

  interface PartView { id: string; label: string; right: string; done: boolean; pct: number; wait: boolean; busy: boolean }
  const partsOf = (st: SetupState): PartView[] => {
    const parts: PartView[] = st.lanes.map((l) => {
      const label = /^CUDA/.test(l.label) ? `NVIDIA ${l.label}` : l.label;
      const right = l.damaged ? "Removed" : l.state === "failed" ? "Failed" : l.state === "paused" ? "Paused"
        : l.state === "verifying" ? "Verifying" : l.state === "done" ? (l.detail === "Already installed" ? "Already installed" : "Done") : l.step === "unpack" ? "Unpacking" : l.step === "python" ? "Setting up Python" : partText(l.done, l.total);
      return { id: l.id, label, right, done: l.state === "done", pct: l.state === "done" ? 100 : l.total ? Math.min(99, (l.done / l.total) * 100) : 0, wait: false, busy: l.state === "verifying" };
    });
    if (st.engine_only) return parts;
    const loading = st.step === "load" || st.step === "start" || st.step === "config";
    const doneAll = st.state === "done";
    parts.push({ id: "load", label: `Load into the ${card()}`, right: doneAll ? "Done" : loading ? "Loading" : "Next", done: doneAll, pct: doneAll ? 100 : 0, wait: !loading && !doneAll, busy: loading && !doneAll });
    return parts;
  };
  const partClass = (p: PartView): string => `part${p.done ? " done" : ""}${p.wait ? " wait" : ""}`;
  /** What follows the parts: Continue when done, the error and Try again when the setup stopped. */
  const progressFoot = (st: SetupState): string =>
    (st.state === "done" ? `<div class="actions"><button type="button" class="btn primary" data-primary data-continue>Continue</button></div>` : "")
    + (st.state === "failed" ? `<p class="err">${esc(st.error || "The setup stopped.")}</p><div class="actions"><button type="button" class="btn primary" data-primary data-setup>Try again</button><span class="note">${st.lanes.some((l) => l.damaged) ? "The damaged file will download again." : "Finished parts are kept. Partial downloads resume when possible."}</span></div>` : "");

  /** The progress screen's headline and sentence: what is going on, or that it is done and waits for Continue. */
  const progressText = (st: SetupState): { title: string; lede: string } => st.state === "done" && st.engine_only
    ? { title: `The engine is ready on ${where()}.`,
        lede: `${st.already ? "The engine and NVIDIA's libraries were already installed, so nothing was downloaded." : "The engine and NVIDIA's libraries are installed and checked."} Add a folder with your packs or download a model on the Models page.` }
    : st.state === "done"
    ? { title: `Basalt is set up on ${where()}.`,
        lede: `Everything is downloaded, checked and loaded into the ${card()}. Continue when you are ready.` }
    : { title: `Setting up ${where()}.`, lede: S.machine?.kind === "local" ? "If you close Basalt, downloads pick up where they stopped next time." : `You can close this window. Setup keeps going on ${where()}.` };

  /** The setup progress, made once: every part has its own row, and later progress only patches the rows (patchProgress). */
  function progress(st: SetupState): string {
    const rows = partsOf(st).map((p) => `<div class="${partClass(p)}" data-part="${esc(p.id)}"><span class="pl">${esc(p.label)}</span><em><span class="hx">${p.busy ? hexLoad(13) : ""}</span><span class="rt">${esc(p.right)}</span></em><div class="track"><i style="width:${p.pct}%"></i></div></div>`).join("");
    const t = progressText(st);
    return `<section class="screen" data-progress><h1 data-ph>${esc(t.title)}</h1><p class="lede" data-pl>${esc(t.lede)}</p><div class="parts">${rows}</div><div class="foot">${progressFoot(st)}</div></section>`;
  }

  /** Move each part's bar, figure and state in its own row. False when the screen is not the progress, or its parts differ. */
  function patchProgress(st: SetupState): boolean {
    const parts = partsOf(st);
    const rows = [...el.querySelectorAll<HTMLElement>("[data-progress] [data-part]")];
    if (!rows.length || rows.length !== parts.length || rows.some((r, i) => r.dataset.part !== parts[i].id)) return false;
    parts.forEach((p, i) => {
      const r = rows[i];
      if (r.className !== partClass(p)) r.className = partClass(p);
      const set = (sel: string, text: string): void => { const n = r.querySelector(sel)!; if (n.textContent !== text) n.textContent = text; };
      set(".pl", p.label); set(".rt", p.right);
      // the loader is swapped only when it starts or stops, so its animation keeps running
      const hx = r.querySelector<HTMLElement>(".hx")!;
      if ((hx.firstChild !== null) !== p.busy) hx.innerHTML = p.busy ? hexLoad(13) : "";
      r.querySelector<HTMLElement>(".track i")!.style.width = `${p.pct}%`;
    });
    const t = progressText(st);
    for (const [sel, v] of [["[data-ph]", t.title], ["[data-pl]", t.lede]] as const) {
      const n = el.querySelector(sel)!;
      if (n.textContent !== v) n.textContent = v;
    }
    const foot = el.querySelector<HTMLElement>("[data-progress] .foot")!;
    const markup = progressFoot(st);
    if (foot.innerHTML !== markup) foot.innerHTML = markup;
    return true;
  }

  function ready(): string {
    return `<section class="screen wide"><p class="label">${esc(readyName)} is ready on ${esc(where())}</p>`
      + `<h1 class="big"><span id="rate" data-rate="${Math.round(demoRate)}">${Math.round(demoRate)}</span> tok/s</h1>`
      + `<div class="demo"><p class="ask">${esc(DEMO_ASK)}</p><div class="stream" id="out">${esc(demoErr || demoText)}</div></div>`
      + `<div class="actions"><button type="button" class="btn primary" data-primary data-chat>Start chatting</button><button type="button" class="quiet" data-again ${demoOn ? "disabled" : ""}>Run it again</button></div></section>`;
  }

  /** The Ready screen's speed, answer and Run again button, set in place while the answer streams. */
  function paint(): void {
    const r = el.querySelector("#rate"), o = el.querySelector("#out"), again = el.querySelector<HTMLButtonElement>("[data-again]");
    if (r) { r.textContent = String(Math.round(demoRate)); r.setAttribute("data-rate", String(Math.round(demoRate))); }
    if (o) o.textContent = demoErr || demoText;
    if (again) again.disabled = demoOn;
  }

  /** Send the fixed prompt to the real model through the agent and show the speed it measured on the stream. */
  function demo(): void {
    if (demoOn) return;
    demoOn = true; demoText = ""; demoRate = 0; demoErr = "";
    const model = loadedModel();
    const turns: { role: string; content?: string; stats?: string; error?: string }[] = [];
    let id = "", firstAt: number | null = null;
    const finish = (): void => {
      demoOn = false;
      unsub?.(); unsub = null;
      // the agent's own figure for the whole answer replaces the running estimate
      const last = turns.filter((t) => t.role === "assistant").pop();
      const exact = Number(/(\d+) tok\/s/.exec(last?.stats || "")?.[1]);
      if (exact) demoRate = exact;
      if (last?.error && !demoText) demoErr = last.error;
      if (id) void api.agent.request("DELETE", `/a/v1/chats/${id}`).catch(() => undefined);
      paint();
    };
    unsub = api.agent.onEvent((ev) => {
      if (ev.type === "folders" || ev.chat !== id) return;
      if (ev.type === "turns") {
        turns.length = ev.len; turns.splice(ev.from, ev.turns.length, ...(ev.turns as typeof turns));
        const text = turns.filter((t) => t.role === "assistant").pop()?.content || "";
        if (text && text !== demoText) {
          const now = performance.now();
          firstAt ??= now;
          demoText = text;
          // about four characters a token while it streams; the finished answer reports the exact rate
          const r = decodeRate(Math.round(text.length / 4), firstAt, now);
          if (r && text.length > 12) demoRate = r;
          paint();
        }
      } else if (ev.type === "status" && !ev.streaming && id) finish();
    });
    void (async () => {
      try {
        const c = (await api.agent.request("POST", "/a/v1/chats", { ephemeral: true })) as { id: string };
        id = c.id; demoChat = id;
        await api.agent.request("POST", `/a/v1/chats/${id}/send`, { text: DEMO_ASK, agent: "none", think: "off", model: model || "" }, true);
      } catch (x) { demoErr = (x as Error).message || String(x); finish(); }
    })();
  }
  function stopDemo(): void {
    unsub?.(); unsub = null;
    if (demoOn && demoChat) void api.agent.request("POST", `/a/v1/chats/${demoChat}/stop`).finally(() => api.agent.request("DELETE", `/a/v1/chats/${demoChat}`)).catch(() => undefined);
    demoOn = false;
  }

  /** The screen's own skeleton while the machine and its setups are read: what is happening, and the shape of what comes. */
  function loading(): string {
    return `<section class="screen" data-loading><h1 class="wait">${hexLoad(26)}<span>${esc(note)}</span></h1>`
      + `<p class="lede">Nothing is downloaded or changed yet.</p>`
      + `<div class="mcard sk" aria-hidden="true"><div class="mtext"><i class="b1"></i><i class="b2"></i></div><div class="size"><i class="b3"></i></div></div>`
      + `<div class="actions"><button type="button" class="btn primary" disabled>Get started</button></div></section>`;
  }

  function draw(): void {
    if (!machine || (!basics && !blocker())) {
      // the sentence changes in place, so the loader keeps running and the screen does not fade in again
      const at = el.querySelector("[data-loading] h1 span");
      if (at) { if (at.textContent !== note) at.textContent = note; } else html(el, loading());
      return;
    }
    const st = S.setup;
    const busy = !!st && (st.state === "running" || st.state === "failed" || (st.state === "done" && stage !== "ready"));
    if (busy) { if (!patchProgress(st!)) html(el, progress(st!)); return; }
    show(stage, stage === "ready" ? ready() : stage === "models" ? modelList() : welcome());
  }

  // A screen fades in once: redrawn with new facts (a size, a speed) it keeps still, and only a different screen fades.
  let shown = "";
  function show(key: string, markup: string): void {
    const before = el.innerHTML;
    html(el, markup);
    if (el.innerHTML === before) return;
    if (key === shown) el.querySelector(".screen")?.classList.add("still");
    shown = key;
  }

  async function begin(engineOnly = false): Promise<void> {
    if (starting) return;
    starting = true; draw();
    await act(async () => {
      S.setup = await req<SetupState>("POST", "/m/v1/setup", engineOnly ? { engine_only: true } : { setup: pick });
    });
    starting = false; draw();
  }

  const onKey = (e: KeyboardEvent): void => {
    if (e.key === "Enter" && !(e.target as HTMLElement).closest("textarea, input, button") && el.querySelector("[data-primary]:not([disabled])")) el.querySelector<HTMLElement>("[data-primary]")!.click();
  };
  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-models]")) { stage = "models"; nofit = ""; draw(); }
    if (t.closest("[data-back]")) { stage = "welcome"; nofit = ""; draw(); }
    if (t.closest("[data-remote]")) shell.go("machines", "remote");
    const get = t.closest<HTMLElement>("[data-get]");
    if (get) {
      const i = Number(get.dataset.get), s = setups[i];
      if (s?.fit === "no") { nofit = `${catOf(s.model)?.name || s.model} does not fit ${where()}: ${s.fit_note}.`; draw(); return; }
      pick = i; stage = "welcome"; nofit = "";
      // a pick from a list comes back to the can-run screen for that model; only its button starts the setup
      draw();
      void act(fetchFiles).then(draw);
    }
    if (t.closest("[data-setup]")) void begin(S.setup?.engine_only === true);
    if (t.closest("[data-nomodel]")) void begin(true);
    if (t.closest("[data-recheck]")) void act(load);
    if (t.closest("[data-again]")) { (document.activeElement as HTMLElement | null)?.blur(); demo(); paint(); }
    if (t.closest("[data-continue]") && S.setup?.engine_only) { shell.go("models"); return; }
    if (t.closest("[data-continue]")) {
      stage = "ready";
      readyName = catOf(S.setup?.model || "")?.name || cat()?.name || S.setup?.model || "The model";
      // Salty's panel steps aside; the conversation stays in the app's Salty
      const drawer = document.getElementById("drawer");
      if (drawer) drawer.hidden = true;
      demo(); draw();
    }
    if (t.closest("[data-chat]")) { stopDemo(); shell.go("chat"); }
    const u = t.closest<HTMLElement>("[data-open-url]");
    if (u) window.open(u.dataset.openUrl, "_blank");
  });
  return {
    el,
    mount: () => {
      document.body.classList.add("onboarding");
      // first launch on a PC with a GPU: this PC is being paired, and the screen opens again once it is
      if (!S.machine) { note = "Setting up this PC."; draw(); return; }
      void act(load);
      document.addEventListener("keydown", onKey);
      // a failed check reads the machine again by itself, so an updated driver shows without a click
      timer = setInterval(() => { if (machine && !S.setup && blocker()) void load(true).catch(() => {}); }, 5000);
    },
    unmount: () => { if (timer) clearInterval(timer); stopDemo(); document.body.classList.remove("onboarding"); document.removeEventListener("keydown", onKey); },
    update: (why) => {
      if (why !== "setup") return;
      // setup never moves on by itself: Continue does, so a talk with Salty is not cut off
      if (stage !== "ready") {
        draw();
        if (S.setup?.state === "done") el.querySelector<HTMLElement>("[data-continue]")?.focus();
      }
    },
  };
}
