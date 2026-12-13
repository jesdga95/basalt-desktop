// The benchmark the Basalt server's dashboard runs (serve/web/bench.js), against the box's engine through the Manager:
// the rig's four fixtures in their fixed order (conv, struct, prose, prefill; the drafter's proposal width carries state
// across requests, so a reordered or single-fixture run is not comparable), the same payloads, filler and figures. The
// result is drawn as the dashboard's shareable card (card.ts) in the dialog, as a lightbox with Copy image and Save.
import { drawCard, markImage, POSES } from "./card";
import { confirmDialog } from "./dialog";
import { esc } from "./dom";
import { api, req, S, type StateFrame } from "./store";

export const BENCH_ORDER = ["conv", "struct", "prose", "prefill"] as const;
export type Fixture = (typeof BENCH_ORDER)[number];
export const BENCH_PROMPTS: Record<Exclude<Fixture, "prefill">, string> = {
  conv: "Explain how a B-tree differs from an LSM tree, with a worked example of each. About 600 words.",
  struct: 'Output a JSON array of 200 objects, no prose, no fence. Keys in order: "id" (1..200), "name" ("item_"+id), "category" (cycle alpha,beta,gamma,delta), "value" (id*7), "active" (true if id even), "tags" (["t1","t2"]). Start with [ end with ].',
  prose: "Write an essay on the Odyssey.",
};
export const BENCH_PARAMS: Record<Exclude<Fixture, "prefill">, [number, number]> = { conv: [1200, 0.6], struct: [8192, 0], prose: [1200, 0.6] };
const BENCH_FILLER_CHARS = 32700; // ~16.7k Qwen tokens, the size bench.sh reads from /etc/services

export const benchPayload = (id: Exclude<Fixture, "prefill">, model: string) => ({ model, messages: [{ role: "user", content: BENCH_PROMPTS[id] }],
  max_tokens: BENCH_PARAMS[id][0], temperature: BENCH_PARAMS[id][1], chat_template_kwargs: { enable_thinking: false } });

/** The prefill filler: a seeded stand-in for /etc/services (names, port/proto, a short comment), the same text on every
 * machine and the same as the dashboard's. */
export function benchFiller(chars = BENCH_FILLER_CHARS): string {
  let a = 20260910;
  const rnd = () => { a |= 0; a = a + 0x6D2B79F5 | 0; let t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; };
  const pick = <T>(l: T[]): T => l[Math.floor(rnd() * l.length)];
  const syl = ["ba", "ko", "ne", "tri", "su", "mx", "dh", "ra", "qu", "li", "vo", "ze", "pro", "net", "sync", "dat", "mon", "gw", "ssl", "rpc", "ftp", "smt", "ldap", "ntp", "x11"];
  const words = ["service", "gateway", "remote", "control", "protocol", "server", "agent", "daemon", "transfer", "session", "monitor", "relay", "name", "mail", "port", "bridge", "access", "message", "registry", "channel"];
  let out = "";
  while (out.length < chars) {
    let name = ""; for (let i = 0, n = 3 + Math.floor(rnd() * 3); i < n; i++) name += pick(syl);
    const port = 1 + Math.floor(rnd() * 65535), proto = rnd() < .5 ? "tcp" : "udp";
    out += `${name}\t\t${port}/${proto}\t\t# ${pick(words)}${rnd() < .5 ? " " + pick(words) : ""}\n`;
  }
  return out.slice(0, chars);
}
export const benchPrefillPayload = (model: string, nonce: number) => ({ model, messages: [{ role: "user",
  content: `Document ${nonce}:\n` + benchFiller() + "\n\nIn one sentence, what is this document?" }],
  max_tokens: 32, temperature: 0, chat_template_kwargs: { enable_thinking: false } });
export const benchBody = (id: Fixture, model: string, nonce: number) => (id === "prefill" ? benchPrefillPayload(model, nonce) : benchPayload(id, model));

/** Tokens per verify pass (accepted drafts plus the target's own) and the acceptance; null without draft counters. */
export function benchSpec(n: number, draftN: number, accepted: number): { acc: number; len: number } | null {
  if (!(draftN > 0) || !(n > accepted)) return null;
  return { acc: 100 * accepted / draftN, len: n / (n - accepted) };
}
interface Timings { n: number; tps: number; promptN: number; promptTps: number; draftN: number; accepted: number; spec: { acc: number; len: number } | null; est: boolean }
/** One response's figures: the server's `timings` when it has them; per field, else usage over the wall clock (estimated). */
export function benchTimings(resp: StateFrame | null, wallMs: number): Timings | null {
  const t = (resp && resp.timings) || {}, u = (resp && resp.usage) || {}, ok = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v > 0, s = wallMs / 1000;
  let est = false;
  const take = (v: unknown, fb: number) => { if (ok(v)) return v; est = true; return fb; };
  const n = ok(t.predicted_n) ? t.predicted_n : ok(u.completion_tokens) ? u.completion_tokens : 0;
  const promptN = ok(t.prompt_n) ? t.prompt_n : ok(u.prompt_tokens) ? u.prompt_tokens : 0;
  if (!n && !promptN) return null;
  const tps = take(t.predicted_per_second, n && s > 0 ? n / s : 0), promptTps = take(t.prompt_per_second, promptN && s > 0 ? promptN / s : 0);
  const dn = ok(t.draft_n) ? t.draft_n : 0, da = typeof t.draft_n_accepted === "number" ? t.draft_n_accepted : 0;
  return { n, tps, promptN, promptTps, draftN: dn, accepted: da, spec: benchSpec(n, dn, da), est: est || !resp?.timings };
}
export interface Row { tps: number; n: number; acc?: number | null; len?: number | null; est: boolean }
/** What a fixture keeps: generation rows read decode, prefill reads the prompt rate. */
export const benchRow = (id: Fixture, T: Timings): Row => (id === "prefill" ? { tps: T.promptTps, n: T.promptN, est: T.est }
  : { tps: T.tps, n: T.n, acc: T.spec ? T.spec.acc : null, len: T.spec ? T.spec.len : null, est: T.est });

const shortGpu = (s: unknown) => String(s || "").replace(/^NVIDIA\s+/i, "").replace(/^GeForce\s+/i, "");
const shortCpu = (s: unknown) => String(s || "").replace(/\((R|TM)\)/gi, "").replace(/\s+\d+-Core Processor$/i, "")
  .replace(/\s+CPU\s+@.*$/i, "").replace(/\s+Processor$/i, "").replace(/\s+/g, " ").trim();
const buildOf = (e: StateFrame) => [e.version ? (/^v/.test(String(e.version)) ? String(e.version) : `v${e.version}`) : "",
  e.commit && e.commit !== "unknown" ? String(e.commit) : ""].filter(Boolean).join(" · ");
const isNum = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

export interface Rig { model: string; ready: boolean; busy: boolean; gpu: string; cpu: string; build: string }
/** What the card shows, read from the engine's state frame as the dashboard's rig() reads it. */
export function rig(M: StateFrame | null = S.frame): Rig {
  const st = (M && M.hardware_static) || {}, hw = (M && M.hardware) || {}, live = (M && M.live) || {}, eng = (M && M.engine) || {};
  const gpu = ((st.gpus || []) as StateFrame[]).map((g) => shortGpu(g.name)).filter(Boolean).join(" + ");
  const ram = isNum(hw.ram_total) && hw.ram_total > 0 ? `${Math.round(hw.ram_total / 1024 ** 3)} GB RAM` : "";
  const cpu = [shortCpu(st.cpu_name), ram].filter(Boolean).join("  /  ");
  const m = M && ((M.models || []) as StateFrame[]).find((x) => x.status?.value === "loaded" && !x.asleep);
  const busy = live.state === "reading" || live.state === "generating" || live.state === "loading" || live.queued > 0 || ((live.slots || {}).active || 0) > 0;
  return { model: m ? m.id : "", ready: !!m && live.state !== "asleep", busy, gpu, cpu, build: buildOf(eng) };
}

export interface Result { model: string; gpu: string; cpu: string; build: string; rows: Partial<Record<Fixture, Row>>; at: number }

const LABEL: Record<Fixture, string> = { conv: "Conversation", struct: "Structured JSON", prose: "Prose", prefill: "Prefill (16K)" };
/** The last result on this computer, so the icon opens the card again without a new run. */
const KEY = "basalt.bench";
const saved = (): Result | null => { try { return JSON.parse(localStorage.getItem(KEY) || "null") as Result | null; } catch { return null; } };

/** One fixture against the engine, through the Manager's /v1 proxy. Aborting `signal` closes the connection all the way to
 * the engine, which stops the request. */
async function post(id: Fixture, model: string, signal: AbortSignal): Promise<Row> {
  const t0 = performance.now();
  const j = await req<StateFrame>("POST", "/v1/chat/completions", benchBody(id, model, Date.now()), signal);
  const T = benchTimings(j, performance.now() - t0);
  if (!T) throw new Error("the engine answered with no tokens");
  return benchRow(id, T);
}

/** The benchmark from the loaded model's row: the last card when there is one (with Run again), else a run first. */
export async function benchmark(fresh = false): Promise<void> {
  const prev = saved();
  const opener = document.activeElement;
  if (prev && !fresh) { await showCard(prev, opener); return; }
  const r = rig();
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
      rows[id] = await post(id, r.model, ctl.signal);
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
