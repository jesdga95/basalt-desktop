// What fits: the engine's own plan of a start (`basalt --gpu-plan`, its memory section) drawn as a verdict, a bar per
// card (one to eight) and one for system RAM, the longest context per KV format, and the changes that make a start that
// does not fit fit: a shorter context, another KV format, another card, one more card or the other gpu-mode. The Manager runs the plan (POST /m/v1/models/fit); nothing here does memory math of its own beyond adding up
// the plan's parts for the bars.
import { esc, hs, type Status } from "./dom";

export interface KvUse { bytes: number; per_token: number; full: number }
export interface CardPlan {
  device: number; visible: number; role: "main" | "peer" | "split"; free: number; total: number; reserve: number;
  /** Of `free`: what the running engine holds there, which the restart frees (absent from an engine before the field). */
  reclaimed?: number;
  weights: number; kv: KvUse; workspace: number; runtime: number; vision: number;
  experts: { count: number; full: number; bytes: number; share: number }; used: number;
}
export interface HostPlan { experts: number; expert_bytes: number; ple_mode: string; ple: number; pinned: number; total: number; available: number }
export interface Memory {
  kv: string; context: number; verdict: "fits" | "ram" | "no"; why: string;
  experts: { total: number; bytes: number }; cards: CardPlan[]; host: HostPlan;
  largest_context: Record<string, { starts: number; fits: number }>;
}
export interface PlanCard { visible: number; token: string; smi: number; name: string }
/** The Manager's answer: the memory section and the cards it names, or `update` when the engine has no memory section. */
export interface FitAnswer {
  memory?: Memory | null; reason?: string | null; cards?: PlanCard[]; error?: string; update?: string;
  kv?: { supported?: string[]; default?: string; experimental?: string[] } | null; max_context?: number;
  entry?: Record<string, unknown>; from?: "here" | "stub"; setup?: boolean;
}

const short = (name: string): string => name.replace(/^NVIDIA (GeForce )?/, "");
/** Sizes in binary units, as cards are sold: a 32 GB card is 32 GiB. */
export const gbs = (bytes: number): string => { const g = bytes / 1024 ** 3; return `${g < 10 ? g.toFixed(1) : Math.round(g)} GB`; };
const pct = (n: number, all: number): string => `${Math.round((n / all) * 100)}%`;
export const ctxWord = (n: number): string => (n >= 1048576 ? `${+(n / 1048576).toFixed(1)}M` : `${Math.round(n / 1024)}K`);

/** The card's name in the plan, by the position the memory section gives it. */
export function cardName(a: FitAnswer, c: CardPlan): string {
  const p = a.cards?.find((x) => x.visible === c.visible) ?? a.cards?.[c.visible];
  return p ? short(p.name) : `GPU ${c.device}`;
}

/** The verdict as the status mark's colour and words; `detail` is the engine's reason when there is no plan. */
export function verdict(a: FitAnswer | undefined): { st: Status; word: string; detail?: string } {
  if (!a) return { st: "starting", word: MEASURING };
  if (a.update) return { st: "idle", word: a.update };
  const m = a.memory;
  if (!m) return { st: "idle", word: "No fit preview", detail: a.error || a.reason || "" };
  if (m.verdict === "no") return { st: "offline", word: "Doesn't fit" };
  if (m.verdict === "ram") return { st: "starting", word: "Fits, some experts in RAM" };
  const peers = m.cards.filter((c) => c.role !== "main" && (c.experts.count > 0 || c.weights > 0));
  if (peers.length) return { st: "ready", word: "Fits across the cards" };
  return { st: "ready", word: `Fits on the ${cardName(a, m.cards[0])}` };
}

/** What a fit says while its plan runs. */
export const MEASURING = "Measuring on your hardware";

/** A row's fit while its plan runs: the starting mark, slow pulse, and one word. */
export const measuringCell = (): string => `<div class="mfit wait" aria-busy="true">${hs("starting", MEASURING)}<span>Measuring\u2026</span></div>`;

/** The fit panel while its first plan runs: the starting mark beside the words, then a still outline of the bars the
 * plan fills (one per card, then system RAM), in the space they take. */
export function measuring(cards: number): string {
  const bar = (wide: boolean) => `<div class="fit-card"><div class="fit-head"><i class="sk" style="width:${wide ? 34 : 22}%"></i><i class="sk" style="width:18%"></i></div><i class="sk fit-big"></i><div class="fit-legend"><i class="sk" style="width:62%"></i></div></div>`;
  const rows = Array.from({ length: Math.max(1, cards) }, (_, i) => bar(i === 0)).join("") + bar(false);
  return `<div class="fit-wait" aria-busy="true"><div class="fit-verdict">${hs("starting", MEASURING)}<span>${MEASURING}</span></div><div class="fit-split">${rows}</div><p class="fit-note"><i class="sk" style="width:80%"></i></p></div>`;
}

export const mark = (a: FitAnswer | undefined): string => { const v = verdict(a); return hs(v.st, v.detail ? `${v.word}: ${v.detail}` : v.word); };

/** A catalog row's fit in a few words: "Fits · 256K context", "Experts in RAM · 1M context", "Doesn't fit" or "No fit
 * preview" (the reason in the title). The context is the one planned, which the dialog names too. */
export function rowFit(a: FitAnswer | undefined): { st: Status; text: string; title: string } {
  const v = verdict(a), m = a?.memory;
  const title = v.detail ? `${v.word}: ${v.detail}` : v.word;
  if (!a) return { st: v.st, text: "Measuring\u2026", title };
  if (!m) return { st: "idle", text: "No fit preview", title: a.update || title };
  if (m.verdict === "no") return { st: v.st, text: "Doesn't fit", title };
  const ctx = `${ctxWord(m.context)} context`;
  return { st: v.st, text: m.verdict === "ram" ? `Experts in RAM · ${ctx}` : `Fits · ${ctx}`, title };
}

/** Whether the model runs the plan's gpu-mode: false only when the engine refused the mode itself ("gpu-mode split:
 * GLM-5.2 does not run it; it runs peer"), not for a card count or a fit. */
export const runsMode = (a: FitAnswer): boolean => !/^gpu-mode \w+: .* does not run it/.test(a.error ?? "");

/** The longest context that starts with the plan's KV format, or 0. */
export const longest = (m: Memory): number => m.largest_context[m.kv]?.starts ?? 0;

export interface Seg { kind: "taken" | "weights" | "kv" | "work" | "experts" | "reserve" | "ple"; bytes: number; label: string; quiet?: boolean }

/** A card's parts, in the order they are placed, as shares of its memory: what others hold, the weights, the KV cache,
 * the workspace, the experts, and what is kept free. */
export function cardSegs(c: CardPlan, m: Memory): Seg[] {
  const all = m.experts.total || 1;
  const segs: Seg[] = [
    { kind: "taken", bytes: Math.max(0, c.total - c.free), label: `In use ${gbs(Math.max(0, c.total - c.free))}` },
    { kind: "weights", bytes: c.weights, label: `Model ${gbs(c.weights)}` },
    { kind: "kv", bytes: c.kv.bytes, label: c.kv.full > c.kv.bytes ? `KV ${gbs(c.kv.bytes)} now, ${gbs(c.kv.full)} full` : `KV ${gbs(c.kv.bytes)}` },
    { kind: "work", bytes: c.workspace + c.runtime + c.vision, label: `Workspace ${gbs(c.workspace + c.runtime + c.vision)}` },
    // experts that would read 0% keep their sliver of the bar and stay out of the legend
    { kind: "experts", bytes: c.experts.bytes, label: `Experts ${pct(c.experts.count, all)}`, quiet: Math.round((c.experts.count / all) * 100) === 0 },
    { kind: "reserve", bytes: c.reserve, label: `Kept free ${gbs(c.reserve)}` },
  ];
  // a workspace that would read 0.0 GB (an expert tier keeps its prompt buffers in its reserve) is left out
  return segs.filter((s) => s.bytes > 0 && !(s.kind === "work" && s.bytes < 0.05 * 1024 ** 3));
}

/** System RAM's parts: the experts the cards have no room for, the n-gram table when it is read from RAM, and the pinned buffers. */
export function hostSegs(m: Memory): Seg[] {
  const h = m.host;
  const segs: Seg[] = [
    { kind: "experts", bytes: h.expert_bytes, label: `Experts ${gbs(h.expert_bytes)}` },
    { kind: "ple", bytes: h.ple, label: `N-gram table ${gbs(h.ple)}` },
    { kind: "work", bytes: h.pinned, label: `Buffers ${gbs(h.pinned)}` },
  ];
  return segs.filter((s) => s.bytes > 0);
}

const bar = (segs: Seg[], cap: number, cls: string): string =>
  `<div class="${cls}">${segs.map((s) => `<i class="fs-${s.kind}" style="width:${Math.min(100, (s.bytes / cap) * 100).toFixed(2)}%" title="${esc(s.label)}"></i>`).join("")}</div>`;

/** The full split: per card its name, what it uses of its memory and the bar, then system RAM. Up to two cards each bar
 * has its legend; with more the bars are thinner and one legend of the parts they show follows them. */
export function split(a: FitAnswer): string {
  const m = a.memory;
  if (!m) return "";
  const many = m.cards.length > 2;
  const role = (c: CardPlan) => (c.role === "peer" ? ", beside the main card" : "");
  const card = (c: CardPlan) => {
    const segs = cardSegs(c, m), left = c.free - c.used - c.reserve;
    const used = left < 0 ? `over by ${gbs(-left)}` : `${gbs(c.used)} of ${gbs(c.total)}`;
    return row(`${esc(cardName(a, c))}${many ? "" : role(c)}`, used, segs, c.total, many);
  };
  const host = m.host;
  const ram = host.total ? row("System RAM", `${gbs(host.total)} of ${gbs(host.available)} free`, hostSegs(m), Math.max(host.available, host.total), many) : "";
  const legend = many ? legendOnce(m) : "";
  const mode = many ? `<p class="fit-note">${m.cards.length} cards, ${m.cards.some((c) => c.role === "split") ? "the layers divided between them (split)" : "the main card and its peers"}.</p>` : "";
  const freed = m.cards.reduce((n, c) => n + (c.reclaimed ?? 0), 0);
  const restart = freed > 0 ? `<p class="fit-note">Counts the ${gbs(freed)} the running model frees on restart.</p>` : "";
  return `<div class="fit-split${many ? " many" : ""}">${mode}${m.cards.map(card).join("")}${ram}${legend}${restart}</div>`;
}

const kindWord: Record<Seg["kind"], string> = { taken: "In use", weights: "Model", kv: "KV cache", work: "Workspace", experts: "Experts", reserve: "Kept free", ple: "N-gram table" };

/** One legend for many bars: each part that shows on any of them, once. */
function legendOnce(m: Memory): string {
  const kinds = new Set<Seg["kind"]>();
  for (const c of m.cards) for (const s of cardSegs(c, m)) if (!s.quiet) kinds.add(s.kind);
  for (const s of hostSegs(m)) kinds.add(s.kind);
  const order = Object.keys(kindWord) as Seg["kind"][];
  return `<div class="fit-legend">${order.filter((k) => kinds.has(k)).map((k) => `<span><i class="fs-${k}"></i>${kindWord[k]}</span>`).join("")}</div>`;
}

function row(name: string, used: string, segs: Seg[], cap: number, many: boolean): string {
  return `<div class="fit-card"><div class="fit-head"><span>${name}</span><span>${esc(used)}</span></div>${bar(segs, cap, many ? "fit-mid" : "fit-big")}`
    + (many ? "" : `<div class="fit-legend">${segs.filter((s) => !s.quiet).map((s) => `<span><i class="fs-${s.kind}"></i>${esc(s.label)}</span>`).join("")}</div>`) + "</div>";
}

/** Each KV format's longest context: the longest that starts, and the longest with every expert on the cards. */
export function kvTable(m: Memory): string {
  const rows = Object.entries(m.largest_context).map(([kv, l]) => `<tr${kv === m.kv ? ' class="on"' : ""}><td>${esc(kv)}</td><td>${l.starts ? ctxWord(l.starts) : "Does not start"}</td><td>${l.fits ? ctxWord(l.fits) : "None"}</td></tr>`);
  return `<table class="fit-kv"><thead><tr><th>KV cache</th><th>Longest context</th><th>All on the cards</th></tr></thead><tbody>${rows.join("")}</tbody></table>`;
}

/** Why a start does not fit, in one sentence from the plan's numbers (the engine's own words go in the hover title):
 * the weights the main card cannot hold, the experts RAM cannot hold, or the KV cache of the context asked. */
export function whyLine(a: FitAnswer): string {
  const m = a.memory;
  if (!m || m.verdict !== "no") return "";
  if (!m.cards.length) return "The model and its KV cache do not fit on these cards, however its layers are divided.";
  // the main card, or with a split the card with the least room left
  const c = m.cards.some((x) => x.role === "split") ? [...m.cards].sort((x, y) => (x.free - x.reserve - x.used) - (y.free - y.reserve - y.used))[0] : m.cards[0];
  const name = cardName(a, c), room = c.free - c.reserve;
  const beside = c.weights + c.workspace + c.runtime + c.vision;
  if (beside > room) return `The model's weights take ${gbs(c.weights)}, more than the ${name} has free (${gbs(room)}).`;
  if (m.host.total > m.host.available) return `The experts left in RAM need ${gbs(m.host.total)}, more than the ${gbs(m.host.available)} of RAM free.`;
  const asked = `${ctxWord(m.context)} context with ${m.kv} KV`;
  if (c.kv.full > room - beside) return `${asked} needs ${gbs(c.kv.full)} of KV cache, more than the ${name} has left.`;
  return `${asked} leaves the ${name} too little room for the experts it must hold.`;
}

export interface Fix { label: string; set: Record<string, string> }

/** The settings a fix may change: the context, the KV format, the cards ("0,2" or "all") and the gpu-mode. */
export interface Draft { ctx: number; kv: string; gpu: string; mode: string }
export interface Offered { kv: string[]; gpus: { value: string; label: string; total: number }[]; modes: string[] }

const modeWord = (m: string): string => (m === "peer" ? "Run them as peers" : `Run them as ${m}`);

/** The cards a draft picks, as values. */
export const pickedCards = (d: Draft, o: Offered): string[] => (d.gpu && d.gpu !== "all" ? d.gpu.split(",").filter(Boolean) : o.gpus.map((g) => g.value));

/** For a start that does not fit (or whose cards the mode refuses), the card changes worth planning: the card with the
 * most memory alone when one card is picked, one more card (the biggest left), and the other gpu-mode the model runs.
 * The caller plans each; `fixes` keeps those that fit. */
export function alternatives(a: FitAnswer, d: Draft, o: Offered): Fix[] {
  const m = a.memory;
  if (m ? m.verdict !== "no" : !/^gpu-mode /.test(a.error ?? "")) return [];
  const out: Fix[] = [];
  const picked = pickedCards(d, o);
  const big = [...o.gpus].sort((x, y) => y.total - x.total);
  if (picked.length === 1 && big[0] && big[0].value !== picked[0]) out.push({ label: `Use the ${big[0].label}`, set: { gpu: big[0].value } });
  const more = big.find((g) => !picked.includes(g.value));
  if (more && o.modes.length) {
    const cards = [...picked, more.value].sort((x, y) => Number(x) - Number(y));
    const mode = o.modes.includes(d.mode) ? d.mode : o.modes[0];
    out.push({ label: `Add the ${more.label}`, set: { gpu: cards.length === o.gpus.length ? "all" : cards.join(","), mode } });
  }
  if (picked.length > 1) for (const k of o.modes) if (k !== d.mode) out.push({ label: modeWord(k), set: { mode: k } });
  return out;
}

/** For a start that does not fit: the card changes that do (planned by the caller, `tried` by label), the longest
 * context that starts with this KV format, and the other formats offered that start at this context. At most three. */
export function fixes(a: FitAnswer, d: Draft, o: Offered, tried: Map<string, FitAnswer> = new Map()): Fix[] {
  const m = a.memory;
  const out = alternatives(a, d, o).filter((f) => { const t = tried.get(f.label)?.memory; return !!t && t.verdict !== "no"; });
  if (!m || m.verdict !== "no") return out.slice(0, 3);
  const steps = [8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576];
  const best = steps.filter((n) => n <= longest(m) && n < d.ctx).pop();
  if (best) out.push({ label: `Use ${ctxWord(best)} context`, set: { ctx: String(best) } });
  for (const k of o.kv) {
    if (k && k !== m.kv && (m.largest_context[k]?.starts ?? 0) >= d.ctx) out.push({ label: `Switch KV to ${k}`, set: { kv: k } });
  }
  return out.slice(0, 3);
}
