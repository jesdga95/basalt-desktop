// Engine: three readouts live from the state stream (writing, reading, and where the experts or weights sit), the
// recent requests, the slots and cards, the log, the engine's actions, its versions to switch between, and the doctor.
import { esc, fmt, gib, html, num, pos, short, size } from "../dom";
import { tiers } from "../tiers";
import { errText } from "../dom";
import { loadedModel, req, S, type StateFrame } from "../store";
import { confirmDialog } from "../dialog";
import { act, page, shell, type View } from "./view";
import { alias } from "./first";
import { modelName, requestSeries, spark } from "./series";

interface DoctorLine { level: string; what: string; fix: string; text: string }
interface Doctor { ok: boolean; source: string; lines: DoctorLine[] }
interface Release { tag: string; date?: string; notes?: string; pick?: { name: string; size: number } | null; problems?: string[] }
interface EngineInfo { active: string | null; previous: string | null; running: string | null; keep: number; switching: boolean; installed: { tag: string; python: boolean }[] }
/** What the current config means to a version, from the Manager. */
interface Fit { kind: "reads" | "migrate" | "unreadable" | "unknown"; keys?: string[]; from?: number; to?: number }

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
    const decSub = [pos(live.tok_s) ? "writing now" : "last reply", best.decode?.tok_s ? `best ${short(best.decode.tok_s)}` : ""].filter(Boolean).join(" · ");
    const real = reqs.find((x) => x.prompt_ms > 0 && (x.prompt_tokens || 0) - (x.reused || 0) >= 512);
    const pre = pos(live.prefill_tok_s_mean) && live.state === "reading" ? live.prefill_tok_s_mean : real ? ((real.prompt_tokens - (real.reused || 0)) / (real.prompt_ms / 1000)) : 0;
    const preSub = r && pos(r.prompt_tokens) ? `last prompt, ${fmt(r.prompt_tokens)} tokens` : "no prompt yet";
    const series = requestSeries(reqs);
    const t = tiers(f), map = f.experts_map as { kind?: string } | null;
    let third: string;
    if (map?.kind === "weights" || !t) {
      const gpu = pos(eng.gpu_weight_bytes) ? eng.gpu_weight_bytes : 0;
      third = `<span>Weights in VRAM</span><b>${gpu ? gib(gpu) : "-"}<small>GiB</small></b><em>${pos(eng.host_weight_bytes) ? `${gib(eng.host_weight_bytes)} GiB in RAM` : "none in RAM"}</em>`;
    } else {
      const rest = [t.peer ? `${t.peer.toFixed(1)}% on the second card` : "", t.cpu ? `${t.cpu.toFixed(1)}% in RAM` : "", t.ssd ? `${t.ssd.toFixed(1)}% on disk` : ""].filter(Boolean).join(" · ");
      third = `<span>Experts in VRAM</span><b>${t.vram.toFixed(t.vram >= 99.95 ? 0 : 1)}<small>%</small></b><em>${esc(rest || "none in RAM")}</em>`;
    }
    html(box, `<div class="stats"><div class="stat"><span>Writing</span><b>${dec ? short(dec) : "-"}<small>tok/s</small></b><em>${esc(decSub)}</em><svg class="spark" viewBox="0 0 240 46" preserveAspectRatio="none">${spark(series.dec)}</svg></div>`
      + `<div class="stat"><span>Reading</span><b>${pre ? short(pre) : "-"}<small>tok/s</small></b><em>${esc(preSub)}</em><svg class="spark" viewBox="0 0 240 46" preserveAspectRatio="none">${spark(series.pre)}</svg></div>`
      + `<div class="stat">${third}</div></div>`);
  }

  function doctorRows(): string {
    if (!doctor?.lines.length) return "";
    return `<p class="h2 gap">Doctor</p><div class="list">${doctor.lines.map((l) => `<div class="mrow two"><div><b>${esc(l.what)}</b>${l.fix ? `<span>${esc(l.fix)}</span>` : ""}</div><span class="tag${l.level === "ok" ? "" : l.level === "warn" ? " busy" : " bad"}">${esc(l.level === "ok" ? "OK" : l.level === "warn" ? "Warning" : "Problem")}</span></div>`).join("")}</div>`;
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
      h += `<p class="h2">Recent requests</p>` + (reqs.length
        ? `<table class="req"><tbody>${reqs.slice(0, 8).map((r) => `<tr><td>${esc(num(r.time) ? new Date(r.time * 1000).toTimeString().slice(0, 5) : "")}</td><td>${esc(String(r.path || "").replace(/^\/v1\//, "").replace("chat/completions", "Chat").replace("completions", "Completion"))}</td><td>${num(r.prompt_tokens) ? `${fmt(r.prompt_tokens)} in` : "-"}</td><td>${num(r.output_tokens) ? `${fmt(r.output_tokens)} out` : "-"}</td><td>${num(r.decode_tok_s) ? `${Math.round(r.decode_tok_s)} tok/s` : "-"}</td><td>${pos(r.prompt_tokens) && pos(r.reused) ? `${Math.round((r.reused / r.prompt_tokens) * 100)}% cached` : ""}</td><td>${pos(r.drafts_offered) ? `${Math.round((r.drafts_accepted / r.drafts_offered) * 100)}% drafts kept` : ""}</td></tr>`).join("")}</tbody></table>`
        : `<p class="pnull">No request yet. Send one from a chat.</p>`);
      const slots: StateFrame[] = f.slots || [];
      if (slots.length) {
        h += `<p class="h2 gap">Slots</p><table class="req"><tbody>${slots.map((x) => `<tr><td>Slot ${esc(x.id ?? "")}</td><td>${esc(x.state || (x.is_processing ? "Busy" : "Idle"))}</td><td>${num(x.n_past) ? `${fmt(x.n_past)} tokens` : num(x.tokens) ? `${fmt(x.tokens)} tokens` : "-"}</td><td>${num(x.tok_s) ? `${x.tok_s.toFixed(1)} tok/s` : "-"}</td></tr>`).join("")}</tbody></table>`;
      }
      const hw = f.hardware || {}, st = f.hardware_static || {};
      const cards = (hw.gpus || []).map((g: StateFrame, i: number) => `<tr><td>${esc(shortCard(st.gpus?.[i]?.name || g.name || `GPU ${g.index}`))}</td><td>${num(g.util) ? `${Math.round(g.util)}% busy` : "-"}</td><td>${pos(g.mem_total) ? `${gib(g.mem_used)} of ${gib(g.mem_total, 0)} GB` : "-"}</td><td>${num(g.power) ? `${Math.round(g.power)} W` : "-"}${num(g.temp) ? ` · ${Math.round(g.temp)} °C` : ""}</td><td>${num(g.pcie_rx_mb) ? `PCIe ${((g.pcie_rx_mb + (g.pcie_tx_mb || 0)) / 1024).toFixed(1)} GB/s` : ""}</td></tr>`);
      if (num(hw.cpu)) cards.push(`<tr><td>CPU</td><td>${Math.round(hw.cpu)}% busy</td><td>${pos(hw.ram_total) ? `${gib(hw.ram_used, 0)} of ${gib(hw.ram_total, 0)} GB RAM` : "-"}</td><td>${num(hw.cpu_temp) ? `${Math.round(hw.cpu_temp)} °C` : ""}</td><td></td></tr>`);
      if (cards.length) h += `<p class="h2 gap">Hardware</p><table class="req"><tbody>${cards.join("")}</tbody></table>`;
      if (s === "running") h += doctorRows();
    }
    h += `<div class="pact">${acts.join("")}</div>`;
    html(box, h);
  }

  function drawVersions(): void {
    const box = el.querySelector(".eng-ver") as HTMLElement;
    if (!showVersions) { box.innerHTML = ""; return; }
    if (!info) { html(box, `<p class="h2 gap">Versions</p><p class="pnull">Reading the installed engines</p>`); return; }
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
      if (sw || dl) {
        const step = dl && dl.step === "download" && dl.total ? `Downloading ${Math.floor((dl.done / dl.total) * 100)}%` : (dl?.step === "python" ? "Setting up Python" : sw?.step || dl?.step || "");
        right = `<span class="tag busy">${esc(step)}</span>`;
      } else if (info?.active === r.tag) {
        right = `<span class="tag">${info.running === r.tag ? "Running" : "Current"}</span>`;
      } else if (inst || r.pick) {
        right = `<button type="button" class="btn" data-switch="${esc(r.tag)}" ${busy ? "disabled" : ""}>Switch</button>`;
      } else {
        right = `<span class="tag dim">${esc((r.problems || ["No build for this server"])[0])}</span>`;
      }
      const facts = [r.date?.slice(0, 10), inst ? "installed" : r.pick ? size(r.pick.size) : "", info?.previous === r.tag ? "previous" : "", r.notes || ""].filter(Boolean).join(" · ");
      return `<div class="mrow two${info?.active === r.tag ? " cur" : ""}"><div><b>Basalt ${esc(r.tag)}</b><span title="${esc(facts)}">${esc(facts)}</span></div><div class="acts2">${right}</div></div>`;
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
  let midAt = 0;
  const seen = new Set<string>();
  return {
    el,
    mount: (arg) => { if ((arg as { versions?: boolean } | undefined)?.versions) showVersions = true; draw(); },
    update(why) {
      if (why === "state" || why === "server") {
        drawTop();
        const now = Date.now();
        if (now - midAt > 1000 || why === "server") { midAt = now; drawSub(); drawMid(); }
      }
      if (why === "log") drawLog();
      if (why === "job") {
        // each finished job once: a failed switch or install says why above the list
        const ended = [...S.jobs.values()].filter((x) => (x.state === "done" || x.state === "failed") && !seen.has(`${x.id}:${x.state}:${x.error ?? ""}`));
        ended.forEach((x) => { seen.add(`${x.id}:${x.state}:${x.error ?? ""}`); if (x.state === "failed" && (x.id.startsWith("switch-") || x.id.startsWith("engine-"))) switchError = x.error || `${x.id} failed`; });
        if (ended.length) void loadVersions(); else drawVersions();
      }
    },
  };
}
