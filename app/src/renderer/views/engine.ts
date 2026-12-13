// Engine: the console's numbers live from the state stream (decode, prefill, the experts map), the cards, the logs, and the
// engine's versions and doctor.
import { area, honeycomb, type ExpertMap } from "../charts";
import { esc, fmt, gib, hero, html, num, pos, short, size } from "../dom";
import { tiers } from "../salty";
import { req, S, type StateFrame } from "../store";
import { act, page, shell, type View } from "./view";

type Tab = "req" | "slots" | "hw" | "versions";
interface DoctorLine { level: string; what: string; fix: string; text: string }
interface Doctor { ok: boolean; source: string; lines: DoctorLine[] }
interface Release { tag: string; date?: string; pick?: { name: string; size: number } | null; problems?: string[] }
interface EngineInfo { active: string | null; installed: { tag: string; python: boolean }[] }

export function engineView(): View {
  const el = page("engine", `<div class="heroes"></div><div class="lower"><div style="display:flex;flex-direction:column;min-height:0"><div class="views" id="tabs"></div><div class="tabpane"></div></div><div class="log"></div></div>`);
  let tab: Tab = S.server.state === "running" ? "req" : "versions";
  let doctor: Doctor | null = null, releases: Release[] | null = null, info: EngineInfo | null = null;
  let builtFor = "";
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
    const rows = (releases || []).slice(0, 8).map((r) => {
      const inst = info?.installed.find((i) => i.tag === r.tag);
      const job = jobs.find((j) => j.id === `engine-${r.tag}` && j.state === "running");
      const right = job ? `<span class="acc">${esc(job.step || "")} ${job.total ? `${Math.floor((job.done / job.total) * 100)}%` : ""}</span>`
        : info?.active === r.tag ? `<span class="ok">active</span>`
        : inst ? `<button type="button" class="btn q" data-activate="${esc(r.tag)}">Use this version</button>`
        : r.pick ? `<button type="button" class="btn" data-install="${esc(r.tag)}">Install · ${esc(size(r.pick.size))}</button>` : `<span class="dim">${esc((r.problems || ["no build for this platform"])[0])}</span>`;
      return `<div class="mrow" style="cursor:default"><div><div class="nm">Basalt ${esc(r.tag)}</div><div class="fx">${esc(r.pick?.name || "")}${r.date ? ` · ${esc(r.date.slice(0, 10))}` : ""}</div></div><div class="r">${right}</div></div>`;
    });
    const fails = jobs.filter((j) => j.state === "failed").map((j) => `<div class="err-line">${esc(j.id)}: ${esc(j.error || "failed")}</div>`).join("");
    return `<div style="padding-top:10px">${fails}${rows.join("") || '<div class="note" style="padding:14px 0">Asking GitHub for releases...</div>'}</div>`
      + (doctor && S.server.state === "running" ? `<div class="lbl" style="margin:22px 0 10px">Doctor</div><div class="doctor">${doctor.lines.map((l) => `<div><span class="${l.level === "ok" ? "ok" : l.level === "warn" ? "warn" : "err"}">${esc(l.level)}</span> ${esc(l.what)}</div>`).join("")}</div>` : "");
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
    const ins = t.closest<HTMLElement>("[data-install]");
    if (ins) { void act(() => req("POST", "/m/v1/engine/install", { tag: ins.dataset.install })); return; }
    const a = t.closest<HTMLElement>("[data-activate]");
    if (a) void act(() => req("POST", "/m/v1/engine/activate", { tag: a.dataset.activate })).then(loadVersions);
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
        const ended = [...S.jobs.values()].filter((x) => x.state === "done" && !seen.has(x.id));
        ended.forEach((x) => seen.add(x.id));
        if (ended.length) void loadVersions(); else drawPane();
      }
    },
    unmount: () => ro.disconnect(),
  };
}
