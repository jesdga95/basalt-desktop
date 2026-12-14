// A model's settings: its entry in basalt_config.json, edited beside the engine's plan of the draft. Each setting is a
// field with its value and a short hint that opens a menu (the check on the picked item; Cards takes several and stays
// open). The plan beside it is the verdict, a bar per card and one for system RAM (one compact row per card from three
// cards on, with one legend), measured on the box as the values change. The dialog opens at once; the plan fills in when
// it lands, the newest draft's only.
import { cardSegs, ctxWord, gbs, hostSegs, longest, type CardPlan, type FitAnswer, type Fix, type Memory, type Seg } from "./fit";
import { esc } from "./dom";

/** What the fit preview needs of the engine, said when it has none. */
export const FIT_ENGINE = "v0.7.4";

/** One item of a menu: its value, its words, a short grey hint, and why it cannot be picked (then it is disabled). */
export interface Choice { value: string; label: string; hint: string; why?: string }

const HEX = "M5 0.3l4.5 2.6v5.2L5 10.7 0.5 8.1V2.9z";
const hex = (fill: string, w = 9, cls = "") => `<svg class="hx${cls ? ` ${cls}` : ""}" width="${w}" height="${Math.round(w * 1.1)}" viewBox="0 0 10 11" aria-hidden="true"><path d="${HEX}" fill="${fill}" stroke="${fill === "none" ? "#5f6268" : fill}" stroke-width="1"/></svg>`;
const CHEV = '<svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M3 4.5l3 3 3-3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>';
const CHECK = '<svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><path d="M3 7.2l2.6 2.6L11 4.4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>';

/** A setting as a field: the label, the value and its hint, the chevron; open, the menu below it (the cards one line
 * each from three on). */
export function pickerHtml(key: string, label: string, opts: Choice[], picked: string[], open: boolean, value: string, hint: string): string {
  const items = opts.map((o) => {
    const on = picked.includes(o.value);
    return `<button class="ms-mi" type="button" role="option" aria-selected="${on}" data-k="${esc(key)}" data-v="${esc(o.value)}"${o.why ? ` disabled title="${esc(o.why)}"` : ""}><span>${on ? CHECK : ""}</span><span><b>${esc(o.label)}</b><small>${esc(o.why ?? o.hint)}</small></span></button>`;
  }).join("");
  return `<div class="ms-f" data-field="${esc(key)}"><div class="ms-lbl" id="ms-l-${esc(key)}">${esc(label)}</div><div class="ms-sel"><button class="ms-fld" type="button" data-open="${esc(key)}" aria-haspopup="listbox" aria-expanded="${open}" aria-labelledby="ms-l-${esc(key)}"><b>${esc(value)}</b><small>${esc(hint)}</small>${CHEV}</button>`
    + (open ? `<div class="ms-menu${opts.length > 2 && key === "gpu" ? " tight" : ""}" role="listbox" aria-labelledby="ms-l-${esc(key)}"${key === "gpu" ? ' aria-multiselectable="true"' : ""}>${items}</div>` : "") + `</div></div>`;
}

/** A setting that is on or off: the whole row is the slide switch, its hint under the label's side. */
export function switchHtml(key: string, label: string, hint: string, on: boolean): string {
  return `<div class="ms-f" data-field="${esc(key)}"><button class="tog ms-tog" type="button" role="switch" aria-checked="${on}" data-sw="${esc(key)}"><span><b>${esc(label)}</b><small>${esc(hint)}</small></span><i class="sw"></i></button></div>`;
}

const GIB = 1024 ** 3;
const one = (b: number) => (b / GIB).toFixed(1);
const whole = (b: number) => Math.round(b / GIB);
/** The parts' words as the plan's legend says them: what other programs hold is "Other apps". */
const word = (s: Seg) => (s.kind === "taken" ? s.label.replace(/^In use/, "Other apps") : s.label);
const KIND: [Seg["kind"], string][] = [["taken", "Other apps"], ["weights", "Model"], ["kv", "KV cache"], ["work", "Workspace"], ["experts", "Experts"], ["reserve", "Kept free"], ["ple", "N-gram table"]];

const bar = (segs: Seg[], cap: number) => `<div class="ms-bar">${segs.map((s) => `<i class="fs-${s.kind}" style="width:${Math.min(100, (s.bytes / cap) * 100).toFixed(2)}%"></i>`).join("")}</div>`;
const legend = (items: [Seg["kind"], string][]) => `<div class="ms-legend">${items.map(([k, t]) => `<span><i class="fs-${k}"></i>${esc(t)}</span>`).join("")}</div>`;

/** The card's name as the plan's rows say it: its number and name. */
function cardWord(a: FitAnswer, c: CardPlan, short: boolean): string {
  const p = a.cards?.find((x) => x.visible === c.visible);
  const name = (p?.name ?? `GPU ${c.device}`).replace(/^NVIDIA (GeForce )?/, "");
  return `${c.visible} · ${short ? name.replace(/^RTX /, "") : name}`;
}

/** The verdict in two words and a short line under it. */
export function verdictOf(m: Memory): { word: string; color: string; line: string } {
  if (m.verdict === "no") {
    // the card that is shortest of room, else RAM
    const short = Math.max(0, ...m.cards.map((c) => c.used + c.reserve - c.free));
    const by = short > 0 ? short : Math.max(0, m.host.total - m.host.available);
    return { word: "Doesn't fit", color: "#e0786c", line: by > 0 ? `Short ${gbs(by)}` : "" };
  }
  if (m.verdict === "ram") {
    // what no card holds is in RAM (the cards' own counts can add up past all of them: a peer holds copies)
    // (host.experts is what no card holds once the whole context is in use; a card's `full` is its experts then)
    const grows = m.cards.reduce((n, c) => n + c.experts.full, 0) < m.cards.reduce((n, c) => n + c.experts.count, 0);
    return { word: "Experts in RAM", color: "#d9a35a", line: `${Math.round((1 - m.host.experts / (m.experts.total || 1)) * 100)}% in VRAM${grows ? " when full" : ""}` };
  }
  return { word: "Fits on the cards", color: "#7fbf8e", line: "All VRAM" };
}

export type PlanView = { kind: "measuring" } | { kind: "update" } | { kind: "plan"; a: FitAnswer; fixes: Fix[]; why?: string };

/** The plan panel: measuring, an engine to update, the engine's reason for no plan, or the plan. */
export function planHtml(p: PlanView): string {
  if (p.kind === "measuring") return `<div class="ms-plan" aria-busy="true"><div class="ms-empty"><svg class="ms-pulse" width="24" height="26" viewBox="0 0 10 11" aria-hidden="true"><path d="${HEX}" fill="currentColor"/></svg><h3>Measuring on your hardware</h3></div></div>`;
  if (p.kind === "update") return `<div class="ms-plan"><div class="ms-empty">${hex("none", 24)}<h3>Fit preview</h3><p>Needs ${FIT_ENGINE}</p><button class="btn" type="button" data-update>Update</button></div></div>`;
  const a = p.a, m = a.memory;
  if (!m) {
    if (a.error) { const r = refusalOf(a.error); return `<div class="ms-plan"><div class="ms-empty">${hex("none", 24)}<h3>Can't start like this</h3><p${r.known ? "" : ` title="${esc(a.error)}"`}>${esc(r.line)}</p></div></div>`; }
    return `<div class="ms-plan"><div class="ms-empty">${hex("none", 24)}<h3>No fit preview</h3><p>${esc(a.reason || "")}</p></div></div>`;
  }
  const v = verdictOf(m);
  const head = `<div class="ms-verdict"><div>${hex(v.color, 10)}${esc(v.word)}</div>${v.line ? `<p${p.why ? ` title="${esc(p.why)}"` : ""}>${esc(v.line)}</p>` : ""}</div>`
    + (p.fixes.length ? `<div class="fit-fix">${p.fixes.map((f) => `<button type="button" class="btn" data-set="${esc(JSON.stringify(f.set))}">${esc(f.label)}</button>`).join("")}</div>` : "");
  const note = m.verdict === "no" ? "" : `<p class="ms-note">Max context ${ctxWord(longest(m))}</p>`;
  const h = m.host, ramCap = Math.max(h.available, h.total);
  if (m.cards.length <= 2) {
    const dev = (name: string, used: string, segs: Seg[], cap: number, extra: string) =>
      `<div class="ms-dev"><div class="ms-top"><span>${esc(name)}</span><span>${esc(used)}</span></div>${bar(segs, cap)}${legend(segs.filter((s) => !s.quiet).map((s) => [s.kind, word(s)]))}${extra ? `<div class="ms-extra">${esc(extra)}</div>` : ""}</div>`;
    const cards = m.cards.map((c) => dev(cardWord(a, c, false), `${one(c.used)} GB of ${whole(c.total)} GB`, cardSegs(c, m), c.total, c.reclaimed ? `${gbs(c.reclaimed)} reclaimed` : "")).join("");
    const ram = h.total ? dev("System RAM", `${one(h.total)} GB of ${whole(h.available)} GB free`, hostSegs(m), ramCap, "") : "";
    return `<div class="ms-plan">${head}${cards}${ram}${note}</div>`;
  }
  const row = (name: string, segs: Seg[], cap: number, used: string, cls = "") =>
    `<div class="ms-crow${cls}" title="${esc(segs.filter((s) => !s.quiet).map(word).join(" · "))}"><span>${esc(name)}</span>${bar(segs, cap)}<span>${esc(used)}</span></div>`;
  const kinds = new Set<Seg["kind"]>();
  for (const c of m.cards) for (const s of cardSegs(c, m)) if (!s.quiet) kinds.add(s.kind);
  const rows = m.cards.map((c) => row(cardWord(a, c, true), cardSegs(c, m), c.total, `${one(c.used)} / ${whole(c.total)} GB`)).join("")
    + (h.total ? row("RAM", hostSegs(m), ramCap, `${one(h.total)} / ${whole(h.available)} GB`, " ms-ram") : "");
  const freed = m.cards.filter((c) => c.reclaimed).map((c) => `<div class="ms-extra">Card ${c.visible} · ${esc(gbs(c.reclaimed ?? 0))} reclaimed</div>`).join("");
  return `<div class="ms-plan">${head}${legend(KIND.filter(([k]) => kinds.has(k)))}<div class="ms-crows">${rows}</div>${freed}${note}</div>`;
}

/** The context's quick values as hex words: the picked one filled. */
export function quickHtml(values: number[], ctx: number): string {
  return `<div class="ms-words">${values.map((n) => `<button class="ms-word" type="button" data-ctx="${n}" aria-pressed="${n === ctx}">${hex(n === ctx ? "#ff7a3d" : "none")}${ctxWord(n)}</button>`).join("")}</div>`;
}

/** A KV format's hint. */
export const KV_HINT: Record<string, string> = { fp16: "Full precision", int8: "Near-lossless", nvfp4: "Smallest", k8v4: "Compact", k8v5: "Balanced", fp8: "Compact", f32: "Largest" };

/** The Cards field's value: the card, two cards by name, all of them, or how many. */
export function cardsValue(names: string[], picked: string[], all: number): string {
  if (picked.length === all && all > 2) return `All ${all} cards`;
  if (picked.length > 2) return `${picked.length} cards`;
  return names.join(" + ");
}

/** A peer refusal for its card count ("gpu-mode peer: X takes at most 4 cards (...)"): that most, else 0. */
export const peerMost = (a: FitAnswer): number => Number(/^gpu-mode peer: .* takes at most (\d+) cards/.exec(a.error ?? "")?.[1] ?? 0);

/** What the engine's refusal of a start says in the app's words: a few words, `known` when the engine's text is one the
 * app maps (an unmapped one gets a generic line, and the engine's text goes in its hover). */
export function refusalOf(error: string): { line: string; known: boolean } {
  const say = (line: string) => ({ line, known: true });
  const mode = /^gpu-mode (\w+)/.exec(error)?.[1];
  const Mode = mode ? mode[0].toUpperCase() + mode.slice(1) : "Mode";
  if (/^gpu-mode \w+: gpu names one card/.test(error)) return say("Mode needs two cards");
  if (/^gpu-share: gpu names one card/.test(error)) return say("Shares need two cards");
  const most = /^gpu-mode \w+: .* takes at most (\d+) cards/.exec(error)?.[1];
  if (most) return say(`Max ${most} cards`);
  if (/^gpu-mode \w+: .* does not run it/.test(error)) return say(`${Mode} not supported`);
  if (/^gpu-mode \w+: .* (is|runs peer on) .*(cards|build)/.test(error) || /^gpu-mode \w+: .* is .*; (split and tensor|peer) /.test(error)) return say("Card not supported");
  if (/^gpu \d+: .* is .*(main card must be|cards)/.test(error) || /^gpu \d+: [^:]* is (sm_|an? )/.test(error)) return say("Card not supported");
  if (/^gpu \d+: (\d+ GPUs? (is|are) visible|no GPU is visible)/.test(error) || /no GPU is visible/.test(error)) return say("Card not found");
  if (/^gpu "/.test(error) || /^gpu \d+: GPU \d+ is listed twice/.test(error)) return say("Cards not valid");
  if (/^gpu-mode "/.test(error)) return say("Mode not valid");
  if (/^gpu-share "/.test(error)) return say("Shares not valid");
  if (/^gpu \S+ names \d+ cards: set gpu-mode/.test(error)) return say("Pick a card mode");
  if (/not enough memory|out of memory|does not fit/i.test(error)) return say("Not enough memory");
  return { line: "Engine said no", known: false };
}

/** What a card mode does for a kind of model: dense models decode on the main card (a peer only reads prompts), a mixture
 * of experts spills the experts that do not fit to the other card; split divides the layers for both. Unknown kind: no claim. */
export type Kind = "dense" | "moe" | null;
export const MODE_HINT = (mode: string, kind: Kind): string =>
  mode === "split" ? "Layers divided" : kind === "dense" ? "Prompt help" : kind === "moe" ? "Expert overflow" : "Peer card";

/** The kind of a model: its catalog row's type when it has one, else its plan's (no routed experts means dense). A model
 * whose plan keeps its experts inside the weights has a row that says so. */
export function kindOf(a: FitAnswer | undefined, type: string | undefined): Kind {
  if (type === "dense" || type === "moe") return type;
  return a?.memory ? (a.memory.experts.total === 0 ? "dense" : "moe") : null;
}

/** The entry a draft of settings makes: the cards as a list whenever a mode goes with them (an unset gpu is the first
 * card alone, so a mode beside it is refused), and the gpu-mode only with two cards or more. */
export function draftEntry(x: { ctx: string; kv: string; gpu: string; mode: string; ple: string; pool: string }, cards: string[], gpuNow: string): Record<string, unknown> {
  const on = x.gpu === "all" ? cards : x.gpu ? x.gpu.split(",").filter(Boolean) : cards.slice(0, 1);
  const gpu = x.gpu === "all" ? (on.length > 1 || gpuNow ? cards.join(",") : "") : x.gpu;
  return { "max-context": x.ctx ? Math.round(Number(x.ctx)) : null, kv: x.kv || null, gpu: gpu || null, "gpu-mode": on.length > 1 ? x.mode || null : null, "ple-io": x.ple || null, "kv-pool": x.pool || null };
}
