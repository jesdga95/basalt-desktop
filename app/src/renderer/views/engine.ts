// Engine: three readouts live from the state stream (writing, reading, and where the experts or weights sit), the
// recent requests, the slots and cards, the log, the engine's actions, its versions to switch between, and the doctor.
import { esc, fmt, gib, hexLoad, html, num, pos, short, size } from "../dom";
import { chat } from "./chat";
import { tiers } from "../tiers";
import { errText } from "../dom";
import { loadedModel, req, S, type Hardware, type StateFrame } from "../store";
import { confirmDialog } from "../dialog";
import { act, page, shell, type View } from "./view";
import { alias } from "./first";
import { doctorRow, modelName, requestSeries, spark, type DoctorLine } from "./series";

interface Doctor { ok: boolean; source: string; lines: DoctorLine[] }
interface Release { tag: string; date?: string; notes?: string; pick?: { name: string; size: number } | null; problems?: string[] }
interface EngineInfo { active: string | null; previous: string | null; running: string | null; keep: number; switching: boolean; installed: { tag: string; python: boolean }[] }
/** What the current config means to a version, from the Manager. */
interface Fit { kind: "reads" | "migrate" | "unreadable" | "unknown"; keys?: string[]; from?: number; to?: number }

/** A Manager job's step as the row says it: "download" is "Downloading", never the raw word. */
export const STEP_LABELS: Record<string, string> = {
  download: "Downloading", python: "Setting up Python", unpack: "Unpacking", check: "Checking the download",
  stop: "Stopping the engine", swap: "Switching", start: "Starting", health: "Waiting for the engine",
};
export const stepLabel = (step: string | undefined): string =>
  (step && STEP_LABELS[step]) || (step ? step[0].toUpperCase() + step.slice(1) : "Working");

/** Compares two version tags such as v0.7.3 by their numbers: positive when `a` is newer. */
export function newer(a: string, b: string): number {
  const n = (t: string) => t.replace(/^v/, "").split(/[.-]/).map((x) => Number.parseInt(x, 10) || 0);
  const x = n(a), y = n(b);
  for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) - (y[i] ?? 0);
  return 0;
}

/** The confirm row's words for a switch to `tag`, given what the config means to it. */
export function switchWords(tag: string, installed: boolean, running: boolean, fit: Fit | null): { ask: string; copy: boolean } {
  const steps = [installed ? "" : "download it", running ? "restart the engine on it" : "", "go back by itself if it fails to start"].filter(Boolean).join(", ");
  if (fit?.kind === "unreadable") return { ask: `${tag} cannot read ${fit.keys?.join(", ")} in your config. Keep a copy without them for ${tag}? Your config stays as it is.`, copy: true };
  if (fit?.kind === "migrate") return { ask: `Switch to ${tag}? Its migration tool moves your config from v${fit.from} to v${fit.to}, and the current file is kept. It will ${steps}.`, copy: false };
  return { ask: `Switch to ${tag}? It will ${steps}.`, copy: false };
}

/** "A", "A and B", "A, B and C". */
const andList = (xs: string[]): string => (xs.length < 2 ? xs.join("") : `${xs.slice(0, -1).join(", ")} and ${xs[xs.length - 1]}`);

const shortCard = (name: string): string => String(name).replace(/^NVIDIA\s+/i, "").replace(/^GeForce\s+/i, "");

export function engineView(): View {
  const el = page("scroll", `<div class="page"><h1>Engine</h1><p class="sub"></p><div class="eng-top"></div><div class="eng-mid"></div><div class="eng-ver"></div><div class="eng-log"></div></div>`);
  let catalog: { id: string; name: string }[] = [];
  let doctor: Doctor | null = null, releases: Release[] | null = null, info: EngineInfo | null = null;
  let switchError = "";
  let showVersions = false;
  let follow = true;

  async function loadVersions(): Promise<void> {
    [info, doctor, catalog] = await Promise.all([req<EngineInfo>("GET", "/m/v1/engine"), req<Doctor>("GET", "/m/v1/engine/doctor").catch(() => null),
      req<{ catalog: { models: { id: string; name: string }[] } }>("GET", "/m/v1/models").then((r) => r.catalog.models, () => [])]);
    draw();
    releases = await req<Release[]>("GET", "/m/v1/engine/releases").catch(() => []);
    drawVersions();
  }

  function drawSub(): void {
    const f = S.frame;
    const cards = (f?.hardware_static?.gpus || f?.hardware?.gpus || []).map((g: StateFrame) => shortCard(g.name || "")).filter(Boolean);
    const m = loadedModel(), lm = m.toLowerCase(), file = String(f?.engine?.model ?? "");
    const named = catalog.find((c) => alias(c.id) === lm || c.id.toLowerCase() === lm || file.toLowerCase().includes(c.id.toLowerCase()))?.name;
    const parts = [m ? named ?? modelName(file || m) : `Nothing loaded on ${S.machine?.name ?? "this server"}`, andList(cards)];
    (el.querySelector(".sub") as HTMLElement).textContent = parts.filter(Boolean).join(" · ");
  }

  /** The readouts while the engine runs; otherwise what it is doing, Start, and the doctor. */
  function drawTop(): void {
    const box = el.querySelector(".eng-top") as HTMLElement;
    const f = S.frame, running = S.server.state === "running" && !!f;
    if (!running && S.hasModel === false && S.server.state !== "starting") {
      // no model in the config: nothing to serve, so Start would only fail
      html(box, `<div class="list"><div class="mrow two"><div><b>The server needs a model before it can start.</b><span>Add one on the Models page.</span></div>`
        + `<div class="acts2"><button type="button" class="btn primary" data-go="models">Open Models</button></div></div></div>`
        + doctorRows());
      return;
    }
    if (!running) {
      const s = S.server.state;
      const word = s === "starting" ? "The engine is starting" : s === "failed" ? "The engine stopped with an error" : "The engine is stopped";
      html(box, `<div class="list"><div class="mrow two"><div><b>${esc(word)}</b><span>${esc(S.server.error || (s === "starting" ? "Loading the model; the numbers appear when it is ready." : "It runs basalt_config.json on this server."))}</span></div>`
        + `<div class="acts2">${s === "starting" ? `<button type="button" class="btn" data-srv="stop">Stop</button>` : `<button type="button" class="btn primary" data-srv="start">Start the engine</button>`}</div></div></div>`
        + doctorRows());
      return;
    }
    const live = f.live || {}, eng = f.engine || {}, best = f.best || {};
    const reqs: StateFrame[] = Array.isArray(f.requests) ? f.requests : [], r = reqs[0];
    const dec = pos(live.tok_s) ? live.tok_s : r && pos(r.decode_tok_s) ? r.decode_tok_s : 0;
    const decSub = [pos(live.tok_s) ? "Writing now" : "Last reply", best.decode?.tok_s ? `best ${short(best.decode.tok_s)}` : ""].filter(Boolean).join(" · ");
    const real = reqs.find((x) => x.prompt_ms > 0 && (x.prompt_tokens || 0) - (x.reused || 0) >= 512);
    const pre = pos(live.prefill_tok_s_mean) && live.state === "reading" ? live.prefill_tok_s_mean : real ? ((real.prompt_tokens - (real.reused || 0)) / (real.prompt_ms / 1000)) : 0;
    const preSub = real ? `Last long prompt, ${fmt(real.prompt_tokens)} tokens` : r && pos(r.prompt_tokens) ? `Last prompt, ${fmt(r.prompt_tokens)} tokens` : "";
    const series = requestSeries(reqs);
    const t = tiers(f), map = f.experts_map as { kind?: string } | null;
    // the third card: where the weights or the experts sit, with a bar of the share in VRAM at its foot
    let third: string;
    if (map?.kind === "weights" || !t) {
      const gpu = pos(eng.gpu_weight_bytes) ? eng.gpu_weight_bytes : 0, host = pos(eng.host_weight_bytes) ? eng.host_weight_bytes : 0;
      third = stat("Weights in VRAM", gpu ? gib(gpu) : "", "GiB", host ? `${gib(host)} GiB in RAM` : gpu ? "None in RAM" : "Not reported yet", gpu ? bar(gpu / (gpu + host)) : "");
    } else {
      const rest = [t.peer ? `${t.peer.toFixed(1)}% on the second card` : "", t.cpu ? `${t.cpu.toFixed(1)}% in RAM` : "", t.ssd ? `${t.ssd.toFixed(1)}% on disk` : ""].filter(Boolean).join(" · ");
      third = stat("Experts in VRAM", t.vram.toFixed(t.vram >= 99.95 ? 0 : 1), "%", rest || "None in RAM", bar(t.vram / 100));
    }
    html(box, `<div class="stats">${stat("Writing", dec ? short(dec) : "", "tok/s", dec ? decSub : "No reply yet", sparkSvg(series.dec))}`
      + `${stat("Reading", pre ? short(pre) : "", "tok/s", pre ? preSub : "No prompt yet", sparkSvg(series.pre))}${third}</div>`);
  }

  /** A readout card: its label, the value with its unit (left out when there is none), a line under it, and its foot
   * (a sparkline or a bar) on the card's bottom edge. */
  function stat(label: string, value: string, unit: string, sub: string, foot: string): string {
    return `<div class="stat"><span>${esc(label)}</span>${value ? `<b>${esc(value)}<small>${esc(unit)}</small></b>` : ""}${sub ? `<em>${esc(sub)}</em>` : ""}${foot}</div>`;
  }
  const sparkSvg = (v: number[]): string => {
    const line = spark(v);
    return line ? `<svg class="spark" viewBox="0 0 240 28" preserveAspectRatio="none">${line}</svg>` : "";
  };
  const bar = (share: number): string => `<div class="sbar"><i style="width:${Math.max(0, Math.min(1, share)) * 100}%"></i></div>`;

  /** The doctor's checks as settings rows: the hex status, a sentence-case label (the full path is a tooltip), the
   * value at the right, and for a problem its fix. */
  function doctorRows(): string {
    if (!doctor?.lines.length) return "";
    return `<p class="h2 gap">Doctor</p><div class="list checks">${doctor.lines.map(doctorRow).join("")}</div>`;
  }

  /** Recent requests, the slots and the cards, then the engine's actions. */
  function drawMid(): void {
    const box = el.querySelector(".eng-mid") as HTMLElement, f = S.frame;
    const s = S.server.state, model = loadedModel();
    const asleep = !!f?.models?.find?.((m: { id: string; asleep?: boolean }) => m.id === model)?.asleep;
    const btn = (op: string, label: string, _ask: string, cls = "btn") => `<button type="button" class="${cls}" data-op="${op}">${esc(label)}</button>`;
    const acts: string[] = [];
    if (s === "running") {
      acts.push(btn("stop", "Stop the engine", "Stop it?"));
      if (model) acts.push(asleep ? btn("wake", "Wake the model", "Wake it?", "btn bare") : btn("sleep", "Sleep", "Free the VRAM?", "btn bare"), btn("unload", "Unload the model", "Unload it?", "btn bare"));
      else acts.push(btn("load", "Load the configured model", "Load it?", "btn bare"));
    }
    acts.push(`<button type="button" class="btn bare" data-versions>${showVersions ? "Hide versions" : "Switch version"}</button>`, `<button type="button" class="btn bare" data-config>Open the config</button>`);
    let h = "";
    if (f) {
      const reqs: StateFrame[] = f.requests || [];
      // each cell names its column, so a narrow page drops the least useful ones first (app.css)
      const cell = (k: string, v: string) => `<td class="c-${k}">${v}</td>`;
      h += `<p class="h2">Recent requests</p>` + (reqs.length
        ? `<table class="req rq"><tbody>${reqs.slice(0, 8).map((r) => `<tr>${cell("time", esc(num(r.time) ? new Date(r.time * 1000).toTimeString().slice(0, 5) : ""))}`
          + cell("kind", esc(String(r.path || "").replace(/^\/v1\//, "").replace("chat/completions", "Chat").replace("completions", "Completion")))
          + cell("in", num(r.prompt_tokens) ? `${fmt(r.prompt_tokens)} in` : "") + cell("out", num(r.output_tokens) ? `${fmt(r.output_tokens)} out` : "")
          + cell("speed", num(r.decode_tok_s) ? `${Math.round(r.decode_tok_s)} tok/s` : "")
          + cell("cached", pos(r.prompt_tokens) && pos(r.reused) ? `${Math.round((r.reused / r.prompt_tokens) * 100)}% cached` : "")
          + cell("drafts", pos(r.drafts_offered) ? `${Math.round((r.drafts_accepted / r.drafts_offered) * 100)}% drafts kept` : "") + `</tr>`).join("")}</tbody></table>`
        : `<p class="pnull">No request yet. Send one from a chat.</p>`);
      const slots: StateFrame[] = f.slots || [];
      if (slots.length) h += `<p class="h2 gap">Slots</p><div class="list">${slots.map((x, i) => slotRow(x, i)).join("")}</div>`;
      if (s === "running") h += doctorRows();
    }
    h += hardwareRows(S.hardware);
    h += `<div class="pact">${acts.join("")}</div>`;
    html(box, h);
  }

  /** "Slot 1 · idle", or while busy what it does, for which chat, and its tokens and speed. */
  function slotRow(x: StateFrame, i: number): string {
    const n = (num(x.id) ? x.id : i) + 1;
    const busy = x.is_processing === true || (x.state && x.state !== "idle");
    if (!busy) return `<div class="slot"><b>Slot ${n}</b><span>· Idle</span></div>`;
    const c = chat();
    const who = c.convo.streaming ? c.title() || "New chat" : "";
    const tokens = pos(x.ctx_used) ? `${fmt(x.ctx_used)} tokens` : "";
    const speed = pos(x.tok_s) ? `${x.tok_s.toFixed(0)} tok/s` : "";
    const doing = x.state === "prefill" ? "Reading" : "Writing";
    return `<div class="slot busy"><b>Slot ${n}</b><span>${esc(["", doing, who].filter((x, j) => !j || x).join(" · ").trim())}</span><em>${esc([tokens, speed].filter(Boolean).join(" · "))}</em></div>`;
  }

  /** The box's hardware from the Manager's sampler, engine running or not: every card (marked with the model that
   * uses it), RAM, the CPU and the models folder's disk. */
  function hardwareRows(hw: Hardware | null): string {
    if (!hw) return "";
    const model = loadedModel();
    const g = (mib: number) => (mib / 1024).toFixed(1);
    const row = (name: string, cells: [string, string][]) => `<div class="hrow"><b>${esc(name)}</b>${cells.filter(([, v]) => v).map(([k, v]) => `<span class="c-${k}">${esc(v)}</span>`).join("")}</div>`;
    const rows = hw.gpus.map((x) => row(shortCard(x.name), [
      ["vram", x.vram_mib ? `${g(x.used_mib)} of ${g(x.vram_mib)} GB` : ""],
      ["busy", num(x.util) ? `${x.util}% busy` : ""],
      ["power", [num(x.power_w) ? `${Math.round(x.power_w)} W` : "", num(x.temp_c) ? `${x.temp_c} °C` : ""].filter(Boolean).join(" · ")],
      ["use", x.engine_mib != null ? `Used by ${model || "the engine"}` : "Not used"],
    ]));
    rows.push(row("RAM", [["vram", `${g(hw.ram_used_mib)} of ${g(hw.ram_total_mib)} GB`], ["use", hw.engine_ram_mib != null ? `${g(hw.engine_ram_mib)} GB held by the engine` : ""]]));
    rows.push(row(hw.cpu || "CPU", [["busy", `${Math.round(hw.cpu_load)}% busy`], ["power", hw.cores ? `${hw.cores} cores` : ""]]));
    if (hw.disk) rows.push(row("Models folder", [["vram", `${size(hw.disk.free_mib * 1048576)} free of ${size(hw.disk.total_mib * 1048576)}`]]));
    return `<p class="h2 gap">Hardware</p><div class="list hw">${rows.join("")}</div>`;
  }

  function drawVersions(): void {
    const box = el.querySelector(".eng-ver") as HTMLElement;
    if (!showVersions) { box.innerHTML = ""; return; }
    if (!info) { html(box, `<p class="h2 gap">Versions</p><p class="pnull">${hexLoad(14)} Reading the installed engines</p>`); return; }
    const jobs = [...S.jobs.values()];
    const busy = info.switching || jobs.some((j) => j.id.startsWith("switch-") && j.state === "running");
    // every release, and any installed version GitHub no longer lists (or that was installed by hand)
    const list = [...(releases || []), ...info.installed.filter((i) => !releases?.some((r) => r.tag === i.tag)).map((i) => ({ tag: i.tag } as Release))]
      .sort((a, b) => newer(b.tag, a.tag));
    const rows = list.map((r) => {
      const inst = info?.installed.some((i) => i.tag === r.tag);
      const sw = jobs.find((j) => j.id === `switch-${r.tag}` && j.state === "running");
      const dl = jobs.find((j) => j.id === `engine-${r.tag}` && j.state === "running");
      let right: string;
      let bar = "";
      if (sw || dl) {
        const job = dl || sw!;
        const pct = dl && dl.step === "download" && dl.total ? Math.floor((dl.done / dl.total) * 100) : -1;
        right = `<span class="tag busy">${esc(pct >= 0 ? `Downloading ${pct}%` : stepLabel(job.step))}</span>`;
        bar = pct >= 0 ? `<div class="vbar"><i style="width:${pct}%"></i></div>` : "";
      } else if (info?.active === r.tag) {
        right = `<span class="tag">${info.running === r.tag ? "Running" : "Current"}</span>`;
      } else if (inst || r.pick) {
        right = `<button type="button" class="btn" data-switch="${esc(r.tag)}" ${busy ? "disabled" : ""}>Switch</button>`;
      } else {
        right = `<span class="tag dim">${esc((r.problems || ["No build for this server"])[0])}</span>`;
      }
      const facts = [r.date?.slice(0, 10), inst ? "installed" : r.pick ? size(r.pick.size) : "", info?.previous === r.tag ? "previous" : "", r.notes || ""].filter(Boolean).join(" · ");
      return `<div class="mrow two${info?.active === r.tag ? " cur" : ""}"><div><b>Basalt ${esc(r.tag)}</b><span title="${esc(facts)}">${esc(facts)}</span></div><div class="acts2">${right}</div>${bar}</div>`;
    });
    html(box, `<p class="h2 gap">Versions</p><p class="pnull" style="padding-top:0">${esc(`${info.installed.length} installed. Switching to one of them needs no download; the current one and the ${info.keep} most recent others are kept.`)}</p>`
      + (switchError ? `<p class="err">${esc(switchError)}</p>` : "")
      + `<div class="list">${rows.join("") || '<p class="pnull">Asking GitHub for releases</p>'}</div>`
      + (info.previous && !busy ? `<div class="pact"><button type="button" class="btn" data-previous>Go back to ${esc(info.previous)}</button></div>` : ""));
  }

  let logCount = -1;
  function drawLog(): void {
    const box = el.querySelector(".eng-log") as HTMLElement;
    if (!box.firstChild) {
      box.innerHTML = `<p class="h2 gap">Log</p><div class="term logbox"></div>`;
      const t = box.querySelector(".logbox") as HTMLElement;
      t.addEventListener("scroll", () => { follow = t.scrollHeight - t.scrollTop - t.clientHeight < 30; });
    }
    if (S.logs.length === logCount) return;
    logCount = S.logs.length;
    const t = box.querySelector(".logbox") as HTMLElement;
    t.innerHTML = S.logs.slice(-400).map((l) => {
      const cls = /error|failed|traceback/i.test(l.text) ? "e" : /warn/i.test(l.text) ? "w" : l.source === "manager" ? "m" : "";
      return `<div${cls ? ` class="${cls}"` : ""}>${esc(l.text)}</div>`;
    }).join("") || `<div class="m">No log lines yet.</div>`;
    if (follow) t.scrollTop = t.scrollHeight;
  }

  function draw(): void { drawSub(); drawTop(); drawMid(); drawVersions(); drawLog(); }

  async function askSwitch(tag: string): Promise<void> {
    const installed = !!info?.installed.some((i) => i.tag === tag);
    const fit = installed ? await req<Fit>("GET", `/m/v1/engine/fit?tag=${encodeURIComponent(tag)}`).catch(() => null) : null;
    switchError = "";
    await confirmSwitch(tag, switchWords(tag, installed, S.server.state === "running", fit));
  }

  /** The switch, asked in the dialog; a config the target cannot read is offered as a copy to keep. */
  async function confirmSwitch(tag: string, w: { ask: string; copy: boolean }): Promise<void> {
    const yes = await confirmDialog({ title: `Switch to Basalt ${tag}?`, text: w.ask.replace(/^Switch to \S+\? /, ""), yes: w.copy ? "Keep a copy and switch" : "Switch" });
    if (yes) await doSwitch("/m/v1/engine/switch", { tag, config: w.copy ? "copy" : "ask" });
  }

  async function doSwitch(path: string, body?: unknown): Promise<void> {
    switchError = "";
    try {
      await req("POST", path, body);
    } catch (e) {
      // a config the target cannot read comes back as a question, not a failure
      const keys = /cannot read these keys of your config: (.+)$/.exec(errText(e))?.[1]?.split(", ");
      const tag = (body as { tag?: string } | undefined)?.tag;
      if (keys && tag) { void confirmSwitch(tag, switchWords(tag, true, S.server.state === "running", { kind: "unreadable", keys })); return; }
      switchError = errText(e);
    }
    await loadVersions();
  }

  /** What each engine action asks before it runs; one not listed runs at once. */
  const OPS: Record<string, { title: string; text: string; yes: string; danger?: boolean }> = {
    stop: { title: "Stop the engine?", text: "Replies in progress end, and the model leaves the GPU until you start it again.", yes: "Stop", danger: true },
    unload: { title: "Unload the model?", text: "It leaves the GPU; chats wait until a model is loaded again.", yes: "Unload", danger: true },
    sleep: { title: "Put the model to sleep?", text: "Its VRAM is freed; it wakes on the next question, which takes a little longer.", yes: "Sleep" },
  };

  async function serverOp(op: string): Promise<void> {
    if (OPS[op] && !(await confirmDialog(OPS[op]))) return;
    const model = loadedModel();
    const body = op === "unload" || op === "sleep" || op === "wake" ? { model } : op === "load" ? {} : undefined;
    await act(() => req("POST", `/m/v1/server/${op}`, body));
    await shell.refreshServer();
    draw();
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const goEl = t.closest<HTMLElement>("[data-go]");
    if (goEl) { shell.go(goEl.dataset.go as "models"); return; }
    const srv = t.closest<HTMLElement>("[data-srv]");
    if (srv) { void serverOp(srv.dataset.srv as string); return; }
    const op = t.closest<HTMLElement>("[data-op]");
    if (op) { void serverOp(op.dataset.op as string); return; }
    if (t.closest("[data-config]")) { shell.go("settings"); return; }
    if (t.closest("[data-versions]")) { showVersions = !showVersions; drawMid(); drawVersions(); return; }
    const sw = t.closest<HTMLElement>("[data-switch]");
    if (sw) { void askSwitch(sw.dataset.switch as string); return; }
    if (t.closest("[data-previous]")) { void doSwitch("/m/v1/engine/previous"); }
  });

  void act(loadVersions);
  if (!S.hardware) void req<Hardware>("GET", "/m/v1/hardware").then((h) => { S.hardware ??= h; drawMid(); }, () => undefined);
  let midAt = 0;
  const seen = new Set<string>();
  return {
    el,
    mount: (arg) => { if ((arg as { versions?: boolean } | undefined)?.versions) showVersions = true; draw(); },
    update(why) {
      if (why === "configured") { drawTop(); drawMid(); }
      if (why === "state" || why === "server") {
        drawTop();
        const now = Date.now();
        if (now - midAt > 1000 || why === "server") { midAt = now; drawSub(); drawMid(); }
      }
      if (why === "log") drawLog();
      if (why === "hardware" && Date.now() - midAt > 1000) { midAt = Date.now(); drawMid(); }
      if (why === "job") {
        // each finished job once: a failed switch or install says why above the list
        const ended = [...S.jobs.values()].filter((x) => (x.state === "done" || x.state === "failed") && !seen.has(`${x.id}:${x.state}:${x.error ?? ""}`));
        ended.forEach((x) => { seen.add(`${x.id}:${x.state}:${x.error ?? ""}`); if (x.state === "failed" && (x.id.startsWith("switch-") || x.id.startsWith("engine-"))) switchError = x.error || `${x.id} failed`; });
        if (ended.length) void loadVersions(); else drawVersions();
      }
    },
  };
}
