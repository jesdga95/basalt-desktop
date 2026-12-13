// Engine: the console's numbers live from the state stream (decode, prefill, the experts map), the cards, the logs, and the
// engine's versions and doctor.
import { area, honeycomb, type ExpertMap } from "../charts";
import { errText, esc, fmt, gib, hero, html, num, pos, short, size } from "../dom";
import { tiers } from "../tiers";
import { req, S, type StateFrame } from "../store";
import { act, page, shell, type View } from "./view";

type Tab = "req" | "slots" | "hw" | "versions";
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

export function engineView(): View {
  const el = page("engine", `<div class="heroes"></div><div class="lower"><div style="display:flex;flex-direction:column;min-height:0"><div class="views" id="tabs"></div><div class="tabpane"></div></div><div class="log"></div></div>`);
  let tab: Tab = S.server.state === "running" ? "req" : "versions";
  let doctor: Doctor | null = null, releases: Release[] | null = null, info: EngineInfo | null = null;
  let builtFor = "";
  // the one switch being confirmed: its tag, the words and whether it keeps a config copy
  let confirm: { tag: string; ask: string; copy: boolean } | null = null;
  let switchError = "";
  const logEl = el.querySelector(".log") as HTMLElement;
  let follow = true;
  logEl.addEventListener("scroll", () => { follow = logEl.scrollHeight - logEl.scrollTop - logEl.clientHeight < 30; });

  async function loadVersions(): Promise<void> {
    [info, doctor] = await Promise.all([req<EngineInfo>("GET", "/m/v1/engine"), req<Doctor>("GET", "/m/v1/engine/doctor").catch(() => null)]);
    drawHeroes();
    drawPane();
    releases = await req<Release[]>("GET", "/m/v1/engine/releases").catch(() => []);
    drawPane();
  }

  function drawHeroes(): void {
    const box = el.querySelector(".heroes") as HTMLElement;
    const f = S.frame, running = S.server.state === "running" && !!f;
    const mode = running ? "live" : S.server.state;
    if (builtFor !== mode) {
      builtFor = mode;
      box.innerHTML = running
        ? `<div class="hero" id="h-dec"></div><div class="hero" id="h-pre"></div><div class="hero" id="h-exp"></div>`
        : `<div class="hero" style="grid-column:1/3" id="h-off"></div><div class="hero" id="h-doc"></div>`;
    }
    if (!running) {
      const s = S.server.state;
      html(box.querySelector("#h-off") as HTMLElement, `<div class="lbl">Engine</div><div class="v" style="font-size:64px">${esc(s === "starting" ? "starting" : s === "failed" ? "failed" : "stopped")}</div>`
        + `<div class="sub">${esc(S.server.error || (s === "starting" ? "loading the model; the numbers appear when it is ready" : "the engine runs basalt_config.json on this machine"))}</div>`
        + `<div class="ctl">${s === "starting" ? `<button type="button" class="btn q" data-srv="stop">Stop</button>` : `<button type="button" class="btn lg" data-srv="start">Start the engine</button>`}<button type="button" class="btn q" data-config>Open the config</button></div>`);
      html(box.querySelector("#h-doc") as HTMLElement, `<div class="lbl">Doctor<span>${esc(doctor ? (doctor.source === "engine" ? "basalt doctor" : "the Manager's checks") : "")}</span></div>`
        + `<div class="doctor">${(doctor?.lines || []).map((l) => `<div><span class="${l.level === "ok" ? "ok" : l.level === "warn" ? "warn" : "err"}">${esc(l.level)}</span> ${esc(l.what)}${l.fix ? `<div class="fix">${esc(l.fix)}</div>` : ""}</div>`).join("") || '<span class="dim">checking...</span>'}</div>`);
      return;
    }
    const live = f.live || {}, eng = f.engine || {}, best = f.best || {};
    const reqs: StateFrame[] = Array.isArray(f.requests) ? f.requests : [], r = reqs[0];
    const dec = pos(live.tok_s) ? live.tok_s : r && pos(r.decode_tok_s) ? r.decode_tok_s : 0;
    const slots: StateFrame[] = Array.isArray(f.slots) ? f.slots : [];
    const busy = slots.find((s) => s.is_processing);
    const acc = r && pos(r.drafts_offered) ? Math.round((r.drafts_accepted / r.drafts_offered) * 100) : null;
    const decSub = [busy ? `slot ${busy.id ?? ""} · ${busy.state || "answering"}` : pos(live.tok_s) ? live.state : "last request", best.decode?.tok_s ? `best ${short(best.decode.tok_s)}` : "", acc != null ? `drafts accepted ${acc}%` : ""].filter(Boolean).join(" · ");
    heroCell("#h-dec", "Decode", dec ? short(dec) : "-", "tok/s", decSub, f.history?.tok_s, true);
    const real = reqs.find((x) => x.prompt_ms > 0 && (x.prompt_tokens || 0) - (x.reused || 0) >= 512);
    const pre = pos(live.prefill_tok_s_mean) && live.state === "reading" ? live.prefill_tok_s_mean : real ? ((real.prompt_tokens - (real.reused || 0)) / (real.prompt_ms / 1000)) : 0;
    const preSub = r && pos(r.prompt_tokens) ? `last prompt ${fmt(r.prompt_tokens)} tok · cache hit ${Math.round(((r.reused || 0) / r.prompt_tokens) * 100)}%` : "no prompt yet";
    heroCell("#h-pre", "Prefill", pre ? short(pre) : "-", "tok/s", preSub, f.history?.prefill_tok_s_mean, false);
    const t = tiers(f), map = f.experts_map as ExpertMap | null;
    const h = el.querySelector("#h-exp") as HTMLElement;
    if (!h.querySelector("canvas")) h.innerHTML = `<div class="lbl"></div><div class="v" style="font-size:76px"></div><div class="sub legend"></div><canvas class="honey"></canvas>`;
    if (map?.kind === "weights" || (!t && !map)) {
      html(h.querySelector(".lbl") as HTMLElement, "Weights");
      const gpu = pos(eng.gpu_weight_bytes) ? eng.gpu_weight_bytes : 0;
      html(h.querySelector(".v") as HTMLElement, `${hero(gpu ? gib(gpu) : "-")}<small>GiB VRAM</small>`);
      html(h.querySelector(".legend") as HTMLElement, pos(eng.host_weight_bytes) ? `<span class="warn">${gib(eng.host_weight_bytes)} GiB in RAM</span>` : "every weight on the GPU");
    } else {
      html(h.querySelector(".lbl") as HTMLElement, `Experts<span>last request</span>`);
      html(h.querySelector(".v") as HTMLElement, `${hero(t ? t.vram.toFixed(1) : "-")}<small>% VRAM</small>`);
      html(h.querySelector(".legend") as HTMLElement, t ? `<span><i class="sw" style="--c:var(--t-vram)"></i>VRAM <b>${t.vram.toFixed(1)}%</b></span>${t.peer != null ? `<span><i class="sw" style="--c:var(--t-peer)"></i>peer <b>${t.peer.toFixed(1)}%</b></span>` : ""}<span><i class="sw" style="--c:var(--t-cpu)"></i>RAM <b>${t.cpu.toFixed(1)}%</b></span>${t.ssd != null ? `<span><i class="sw" style="--c:var(--t-ssd)"></i>SSD <b>${t.ssd.toFixed(1)}%</b></span>` : ""}` : "no request yet");
    }
    honeycomb(h.querySelector("canvas") as HTMLCanvasElement, map && map.kind !== "weights" ? map : null, t ? [t.vram, t.peer || 0, t.cpu, t.ssd || 0].map((x) => x / 100) : null);
  }

  function heroCell(sel: string, lbl: string, v: string, unit: string, sub: string, hist: unknown, ember: boolean): void {
    const h = el.querySelector(sel) as HTMLElement;
    if (!h.querySelector("canvas")) h.innerHTML = `<div class="lbl">${esc(lbl)}</div><div class="v"></div><div class="sub"></div><canvas class="chart"></canvas>`;
    html(h.querySelector(".v") as HTMLElement, `${hero(v)}<small>${esc(unit)}</small>`);
    html(h.querySelector(".sub") as HTMLElement, esc(sub));
    area(h.querySelector("canvas") as HTMLCanvasElement, Array.isArray(hist) ? hist.slice(-60) : [], ember);
  }

  function drawTabs(): void {
    const f = S.frame, reqs = f?.requests || [], slots = f?.slots || [], gpus = f?.hardware?.gpus || [];
    const T: [Tab, string, string][] = [["req", "Requests", reqs.length ? String(f?.totals?.requests ?? reqs.length) : ""], ["slots", "Slots", slots.length ? String(slots.length) : ""],
      ["hw", "Hardware", gpus.length ? `${gpus.length} GPU` : ""], ["versions", "Versions", info?.active || ""]];
    html(el.querySelector("#tabs") as HTMLElement, T.map(([k, l, n]) => `<a data-tab="${k}" class="${tab === k ? "on" : ""}">${l}${n ? `<em>${esc(n)}</em>` : ""}</a>`).join(""));
  }

  function drawPane(): void {
    drawTabs();
    const p = el.querySelector(".tabpane") as HTMLElement, f = S.frame;
    if (tab === "versions") { html(p, versions()); return; }
    if (!f) { html(p, `<div class="note" style="padding:18px 0">The engine is ${esc(S.server.state)}; this fills in while it runs.</div>`); return; }
    if (tab === "req") {
      const reqs: StateFrame[] = f.requests || [];
      html(p, `<table class="t"><tr><th>Time</th><th>Endpoint</th><th class="n">Prompt</th><th class="n">TTFT</th><th class="n">Output</th><th class="n">Rate</th></tr>`
        + reqs.slice(0, 40).map((r) => `<tr><td>${esc(num(r.time) ? new Date(r.time * 1000).toTimeString().slice(0, 8) : "")}</td><td>${esc(String(r.path || "").replace(/^\/v1\//, "").replace("chat/completions", "chat"))}</td><td class="n">${num(r.prompt_tokens) ? fmt(r.prompt_tokens) : "-"}</td><td class="n">${num(r.ttft_s) ? `${r.ttft_s.toFixed(1)} s` : "-"}</td><td class="n">${num(r.output_tokens) ? fmt(r.output_tokens) : "-"}</td><td class="n">${num(r.decode_tok_s) ? Math.round(r.decode_tok_s) : "-"}</td></tr>`).join("")
        + `</table>${reqs.length ? "" : '<div class="note" style="padding:14px 0">No request yet. Send one from Chat.</div>'}`);
    } else if (tab === "slots") {
      const slots: StateFrame[] = f.slots || [];
      html(p, `<table class="t"><tr><th>Slot</th><th>State</th><th class="n">Context</th><th class="n">Rate</th></tr>`
        + slots.map((s) => `<tr><td>${esc(s.id ?? "")}</td><td>${esc(s.state || (s.is_processing ? "busy" : "idle"))}</td><td class="n">${num(s.n_past) ? fmt(s.n_past) : num(s.tokens) ? fmt(s.tokens) : "-"}</td><td class="n">${num(s.tok_s) ? s.tok_s.toFixed(1) : "-"}</td></tr>`).join("")
        + `</table>${slots.length ? "" : `<div class="note" style="padding:14px 0">${esc(f.live?.slots?.total ? `${f.live.slots.total} slots, ${f.live.slots.active ?? 0} active` : "No slot data in this frame.")}</div>`}`);
    } else {
      const hw = f.hardware || {}, st = f.hardware_static || {};
      const rows = (hw.gpus || []).map((g: StateFrame, i: number) => {
        const name = String(st.gpus?.[i]?.name || g.name || `GPU ${g.index}`).replace(/^NVIDIA\s+/i, "").replace(/^GeForce\s+/i, "");
        const frac = pos(g.mem_total) ? g.mem_used / g.mem_total : 0;
        const pcie = num(g.pcie_rx_mb) ? `${((g.pcie_rx_mb + (g.pcie_tx_mb || 0)) / 1024).toFixed(1)} GB/s` : "-";
        return `<tr><td>${esc(name)}</td><td class="n">${num(g.util) ? `${Math.round(g.util)}%` : "-"}</td><td class="n">${num(g.power) ? `${Math.round(g.power)} W` : "-"}</td><td class="n">${num(g.temp) ? `${Math.round(g.temp)} °C` : "-"}</td><td style="padding-left:24px;width:30%"><div class="bar4"><i style="width:${frac * 100}%"></i></div></td><td>&nbsp; ${pos(g.mem_total) ? `${gib(g.mem_used)} / ${gib(g.mem_total, 0)} GB` : "-"}</td><td class="n">${pcie}</td></tr>`;
      });
      if (num(hw.cpu)) {
        const frac = pos(hw.ram_total) ? hw.ram_used / hw.ram_total : 0;
        rows.push(`<tr><td>CPU</td><td class="n">${Math.round(hw.cpu)}%</td><td class="n">-</td><td class="n">${num(hw.cpu_temp) ? `${Math.round(hw.cpu_temp)} °C` : "-"}</td><td style="padding-left:24px"><div class="bar4"><i style="width:${frac * 100}%"></i></div></td><td>&nbsp; ${pos(hw.ram_total) ? `${gib(hw.ram_used, 0)} / ${gib(hw.ram_total, 0)} GB RAM` : ""}</td><td class="n">-</td></tr>`);
      }
      html(p, `<table class="t"><tr><th>Card</th><th class="n">Load</th><th class="n">Power</th><th class="n">Temp</th><th style="padding-left:24px">VRAM</th><th></th><th class="n">PCIe</th></tr>${rows.join("")}</table>`);
    }
  }

  function versions(): string {
    if (!info) return `<div class="note" style="padding:18px 0">Reading the installed engines...</div>`;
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
      if (confirm?.tag === r.tag) {
        right = `<span class="ask">${esc(confirm.ask)}</span><button type="button" class="btn" data-switch-yes="${esc(r.tag)}">${confirm.copy ? "Keep a copy and switch" : "Switch"}</button><button type="button" class="btn q" data-switch-no>Cancel</button>`;
      } else if (sw || dl) {
        const step = dl && dl.step === "download" && dl.total ? `downloading ${Math.floor((dl.done / dl.total) * 100)}%` : (dl?.step === "python" ? "setting up Python" : sw?.step || dl?.step || "");
        right = `<span class="acc">${esc(step)}</span>`;
      } else if (info?.active === r.tag) {
        right = `<span class="ok">current${info.running === r.tag ? " · running" : ""}</span>`;
      } else if (inst || r.pick) {
        right = `<button type="button" class="btn q" data-switch="${esc(r.tag)}" ${busy ? "disabled" : ""}>Switch to this version</button>`;
      } else {
        right = `<span class="dim">${esc((r.problems || ["no build for this machine"])[0])}</span>`;
      }
      const facts = [r.date?.slice(0, 10), inst ? "installed" : r.pick ? size(r.pick.size) : "", info?.previous === r.tag ? "previous" : ""].filter(Boolean).join(" · ");
      return `<div class="mrow vrow" style="cursor:default"><div class="vl"><div class="nm">Basalt ${esc(r.tag)}</div><div class="fx">${esc(facts)}</div>${r.notes ? `<div class="vn">${esc(r.notes)}</div>` : ""}</div><div class="r">${right}</div></div>`;
    });
    const prev = info.previous && !busy ? `<button type="button" class="btn q" data-previous>Previous version · ${esc(info.previous)}</button>` : "";
    const head = `<div class="vhead"><span class="note">${esc(`${info.installed.length} installed. Switching to one of them needs no download; the current one and the ${info.keep} most recent others are kept.`)}</span>${prev}</div>`;
    return `<div style="padding-top:10px">${head}${switchError ? `<div class="err-line">${esc(switchError)}</div>` : ""}${rows.join("") || '<div class="note" style="padding:14px 0">Asking GitHub for releases...</div>'}</div>`
      + (doctor && S.server.state === "running" ? `<div class="lbl" style="margin:22px 0 10px">Doctor</div><div class="doctor">${doctor.lines.map((l) => `<div><span class="${l.level === "ok" ? "ok" : l.level === "warn" ? "warn" : "err"}">${esc(l.level)}</span> ${esc(l.what)}</div>`).join("")}</div>` : "");
  }

  async function askSwitch(tag: string): Promise<void> {
    const installed = !!info?.installed.some((i) => i.tag === tag);
    const fit = installed ? await req<Fit>("GET", `/m/v1/engine/fit?tag=${encodeURIComponent(tag)}`).catch(() => null) : null;
    confirm = { tag, ...switchWords(tag, installed, S.server.state === "running", fit) };
    switchError = "";
    drawPane();
  }

  async function doSwitch(path: string, body?: unknown): Promise<void> {
    confirm = null; switchError = "";
    try {
      await req("POST", path, body);
    } catch (e) {
      // a config the target cannot read comes back as a question, not a failure
      const keys = /cannot read these keys of your config: (.+)$/.exec(errText(e))?.[1]?.split(", ");
      const tag = (body as { tag?: string } | undefined)?.tag;
      if (keys && tag) confirm = { tag, ...switchWords(tag, true, S.server.state === "running", { kind: "unreadable", keys }) };
      else switchError = errText(e);
    }
    await loadVersions();
  }

  let logCount = -1;
  function drawLog(): void {
    if (S.logs.length === logCount) return;
    logCount = S.logs.length;
    logEl.innerHTML = S.logs.slice(-400).map((l) => {
      const cls = /error|failed|traceback/i.test(l.text) ? "e" : /warn/i.test(l.text) ? "w" : l.source === "manager" ? "m" : "";
      return `<div${cls ? ` class="${cls}"` : ""}>${esc(l.text)}</div>`;
    }).join("") || `<div class="m">No log lines yet.</div>`;
    if (follow) logEl.scrollTop = logEl.scrollHeight;
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const tb = t.closest<HTMLElement>("[data-tab]");
    if (tb) { tab = tb.dataset.tab as Tab; drawPane(); return; }
    const srv = t.closest<HTMLElement>("[data-srv]");
    if (srv) { void act(() => req("POST", `/m/v1/server/${srv.dataset.srv}`)).then(() => shell.refreshServer()); return; }
    if (t.closest("[data-config]")) { shell.go("settings"); return; }
    const sw = t.closest<HTMLElement>("[data-switch]");
    if (sw) { void askSwitch(sw.dataset.switch as string); return; }
    const yes = t.closest<HTMLElement>("[data-switch-yes]");
    if (yes) { const copy = confirm?.copy; void doSwitch("/m/v1/engine/switch", { tag: yes.dataset.switchYes, config: copy ? "copy" : "ask" }); return; }
    if (t.closest("[data-switch-no]")) { confirm = null; drawPane(); return; }
    if (t.closest("[data-previous]")) { void doSwitch("/m/v1/engine/previous"); return; }
  });

  const ro = new ResizeObserver(() => drawHeroes());
  ro.observe(el);
  void act(loadVersions);
  let paneAt = 0;
  const seen = new Set<string>();
  return {
    el,
    mount: () => { drawHeroes(); drawPane(); drawLog(); },
    update(why) {
      if (why === "state" || why === "server") {
        drawHeroes();
        const now = Date.now();
        if (now - paneAt > 1000 || why === "server") { paneAt = now; drawPane(); }
      }
      if (why === "log") drawLog();
      if (why === "job") {
        // each finished job once: a failed switch or install says why above the list
        const ended = [...S.jobs.values()].filter((x) => (x.state === "done" || x.state === "failed") && !seen.has(`${x.id}:${x.state}:${x.error ?? ""}`));
        ended.forEach((x) => { seen.add(`${x.id}:${x.state}:${x.error ?? ""}`); if (x.state === "failed" && (x.id.startsWith("switch-") || x.id.startsWith("engine-"))) switchError = x.error || `${x.id} failed`; });
        if (ended.length) void loadVersions(); else drawPane();
      }
    },
    unmount: () => ro.disconnect(),
  };
}
