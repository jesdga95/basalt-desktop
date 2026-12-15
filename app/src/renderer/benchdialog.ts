import { drawCard, markImage, POSES } from "./card";
import { confirmDialog } from "./dialog";
import { esc } from "./dom";
import { api, req, S, type StateFrame } from "./store";

import { BENCH_ORDER, LABEL, measure, rig, type Fixture, type Result, type Row } from "./bench";

/** The last result on this computer, so the icon opens the card again without a new run. */
const KEY = "basalt.bench";
const saved = (): Result | null => { try { return JSON.parse(localStorage.getItem(KEY) || "null") as Result | null; } catch { return null; } };

/** The benchmark from the loaded model's row: the last card when there is one (with Run again), else a run first. */
export async function benchmark(fresh = false): Promise<void> {
  const prev = saved();
  const opener = document.activeElement;
  if (prev && !fresh) { await showCard(prev, opener); return; }
  const r = rig(S.frame);
  if (!r.ready) { await confirmDialog({ title: "No model to measure", text: "Load a model first; the benchmark runs against it.", yes: "OK" }); return; }
  if (r.busy) { await confirmDialog({ title: "The engine is busy", text: "Let the current reply finish, then run the benchmark: it measures the engine alone.", yes: "OK" }); return; }
  const go = await confirmDialog({ title: "Run the benchmark?", text: `Four measures on ${r.model}: conversation, structured JSON, prose and a 16K-token prompt, the same as the server dashboard's. It takes about a minute, and the engine answers nothing else meanwhile.`, yes: "Run it" });
  if (!go) return;
  const rows: Partial<Record<Fixture, Row>> = {};
  const host = document.createElement("div");
  host.className = "dlg-back bench";
  const ctl = new AbortController();
  const paint = (cur: Fixture | null, t0: number) => {
    host.innerHTML = `<div class="dlg" role="dialog" aria-modal="true" aria-label="Benchmark"><div class="dlg-h"><b>Benchmark</b></div><p>${esc(r.model)}${r.gpu ? ` · ${esc(r.gpu)}` : ""}</p><div class="bt">`
      + BENCH_ORDER.map((id) => `<div class="br"><span>${LABEL[id]}</span><b>${rows[id] ? `${rows[id]!.tps.toLocaleString("en-US", { maximumFractionDigits: id === "prefill" ? 0 : 1, minimumFractionDigits: id === "prefill" ? 0 : 1 })} <small>tok/s</small>` : id === cur ? `${((performance.now() - t0) / 1000).toFixed(1)} s` : ""}</b></div>`).join("")
      + `</div><div class="dlg-acts"><button type="button" class="btn" data-bstop>Cancel</button></div></div>`;
  };
  document.body.append(host);
  host.addEventListener("click", (e) => { if ((e.target as HTMLElement).closest("[data-bstop]")) ctl.abort(); });
  let cur: Fixture | null = null, t0 = performance.now();
  const tick = setInterval(() => { if (!ctl.signal.aborted) paint(cur, t0); }, 200);
  try {
    for (const id of BENCH_ORDER) {
      if (ctl.signal.aborted) return;
      cur = id; t0 = performance.now(); paint(cur, t0);
      rows[id] = await measure(id, r.model, body => req<StateFrame>("POST", "/v1/chat/completions", body, ctl.signal));
    }
  } catch (x) {
    if (!ctl.signal.aborted) await confirmDialog({ title: "The benchmark stopped", text: x instanceof Error ? x.message : String(x), yes: "OK" });
    return;
  } finally {
    clearInterval(tick);
    host.remove();
  }
  if (ctl.signal.aborted) return;
  const result: Result = { model: r.model, gpu: r.gpu, cpu: r.cpu, build: r.build, rows, at: Date.now() };
  localStorage.setItem(KEY, JSON.stringify(result));
  await showCard(result, opener);
}

const ICONS = {
  copy: '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M10.5 5.5V4.5a2 2 0 0 0-2-2h-4a2 2 0 0 0-2 2v4a2 2 0 0 0 2 2h1"/><rect x="5.5" y="5.5" width="8" height="8" rx="2"/></svg>',
  check: '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5 8.5l3 3 6-7"/></svg>',
  close: '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8"/></svg>',
  down: '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2.5v7.5"/><path d="M4.8 7.2L8 10.4l3.2-3.2"/><path d="M3 13.5h10"/></svg>',
  swap: '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 5.5h10l-2.5-2.5"/><path d="M13.5 10.5h-10l2.5 2.5"/></svg>',
};

/** The card as a lightbox, as the server's: the card fills the dialog over the dimmed page, the close X over its corner,
 *  Run again, Switch style, Copy image and Save in the row on it; the note under it is for failures only. */
async function showCard(result: Result, returnTo: Element | null = document.activeElement): Promise<void> {
  const host = document.createElement("div");
  host.className = "scrim bench";
  host.innerHTML = `<div class="shr" role="dialog" aria-modal="true" aria-label="Benchmark card" tabindex="-1"><div class="cv"><canvas width="1200" height="630"></canvas><div class="sc1"></div>`
    + `<button type="button" class="xb" data-bx aria-label="Close">${ICONS.close}</button>`
    + `<div class="bs"><button type="button" class="btn" data-bagain>Run again</button><button type="button" class="btn" data-bstyle>${ICONS.swap}<span>Switch style</span></button>`
    + `<button type="button" class="btn" data-bcopy>${ICONS.copy}<span>Copy image</span></button><button type="button" class="btn" data-bsave>${ICONS.down}<span>Save</span></button></div></div>`
    + `<p class="note" role="status"></p></div>`;
  document.body.append(host);
  (host.querySelector(".shr") as HTMLElement).focus();
  const canvas = host.querySelector("canvas") as HTMLCanvasElement, note = host.querySelector(".note") as HTMLElement, copyBtn = host.querySelector("[data-bcopy]") as HTMLElement;
  let timer = 0;
  await Promise.all(["800 20px Geist", "700 20px Geist", "600 20px Geist", "500 20px Geist", '700 20px "Geist Mono"', '500 20px "Geist Mono"', '400 20px "Geist Mono"'].map((f) => document.fonts.load(f)));
  const card: Record<string, unknown> = { bench: result, model: result.model, gpu: result.gpu, cpu: result.cpu, build: result.build,
    date: new Date(result.at || Date.now()).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" }), markImg: await markImage().catch(() => null) };
  const name = "basalt-" + (result.model || "card").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
  drawCard(canvas, card);
  let lastPose = "";
  const close = () => { clearTimeout(timer); host.remove(); document.removeEventListener("keydown", onKey, true); if (returnTo && document.contains(returnTo)) (returnTo as HTMLElement).focus(); };
  const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); close(); } };
  document.addEventListener("keydown", onKey, true);
  host.addEventListener("mousedown", (e) => { if (e.target === host) close(); });
  host.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-bx]")) close();
    else if (t.closest("[data-bcopy]")) void api.image.copy(canvas.toDataURL("image/png")).then(() => {
      note.textContent = "";
      copyBtn.innerHTML = `${ICONS.check}<span>Copied</span>`;
      clearTimeout(timer);
      timer = window.setTimeout(() => { copyBtn.innerHTML = `${ICONS.copy}<span>Copy image</span>`; }, 1500);
    }, (x) => { note.textContent = String(x?.message || x); });
    else if (t.closest("[data-bsave]")) void api.image.save(canvas.toDataURL("image/png"), `${name}${card.pose ? "-salty" : ""}.png`).then((p) => { if (p) note.textContent = `Saved to ${p}`; }, (x) => { note.textContent = String(x?.message || x); });
    else if (t.closest("[data-bagain]")) { close(); void benchmark(true); }
    else if (t.closest("[data-bstyle]")) {
      // the serious card and Salty's, a new pose (not the last one) each time Salty comes up, as the dashboard does
      if (card.pose) { card.pose = null; drawCard(canvas, card); return; }
      const keys = Object.keys(POSES).filter((k) => k !== lastPose), k = keys[Math.floor(Math.random() * keys.length)];
      const img = new Image(); img.src = `salty-card-${k}.webp`;
      void img.decode().catch(() => null).then(() => { lastPose = k; card.pose = k; card.saltyImg = img; drawCard(canvas, card); });
    }
  });
}
