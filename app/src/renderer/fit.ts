// What fits: the engine's own plan of a start (`basalt --gpu-plan`, its memory section) drawn as a verdict, a bar per
// card and one for system RAM, the longest context per KV format, and the changes that make a start that does not fit
// fit. The Manager runs the plan (POST /m/v1/models/fit); nothing here does memory math of its own beyond adding up
// the plan's parts for the bars.
import { esc, hs, type Status } from "./dom";

export interface KvUse { bytes: number; per_token: number; full: number }
export interface CardPlan {
  device: number; visible: number; role: "main" | "peer" | "split"; free: number; total: number; reserve: number;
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
  entry?: Record<string, unknown>; from?: "here" | "stub";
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
  if (!a) return { st: "idle", word: "Planning" };
  if (a.update) return { st: "idle", word: a.update };
  const m = a.memory;
  if (!m) return { st: "idle", word: "No fit preview", detail: a.error || a.reason || "" };
  if (m.verdict === "no") return { st: "offline", word: "Does not fit" };
  if (m.verdict === "ram") return { st: "starting", word: "Fits, some experts in RAM" };
  const peers = m.cards.filter((c) => c.role !== "main" && (c.experts.count > 0 || c.weights > 0));
  if (peers.length) return { st: "ready", word: "Fits across the cards" };
  return { st: "ready", word: `Fits on the ${cardName(a, m.cards[0])}` };
}

export const mark = (a: FitAnswer | undefined): string => { const v = verdict(a); return hs(v.st, v.detail ? `${v.word}: ${v.detail}` : v.word); };

/** The longest context that starts with the plan's KV format, or 0. */
export const longest = (m: Memory): number => m.largest_context[m.kv]?.starts ?? 0;

export interface Seg { kind: "taken" | "weights" | "kv" | "work" | "experts" | "reserve" | "ple"; bytes: number; label: string }

/** A card's parts, in the order they are placed, as shares of its memory: what others hold, the weights, the KV cache,
 * the workspace, the experts, and what is kept free. */
export function cardSegs(c: CardPlan, m: Memory): Seg[] {
  const all = m.experts.total || 1;
  const segs: Seg[] = [
    { kind: "taken", bytes: Math.max(0, c.total - c.free), label: `In use ${gbs(Math.max(0, c.total - c.free))}` },
    { kind: "weights", bytes: c.weights, label: `Model ${gbs(c.weights)}` },
    { kind: "kv", bytes: c.kv.bytes, label: c.kv.full > c.kv.bytes ? `KV ${gbs(c.kv.bytes)} now, ${gbs(c.kv.full)} full` : `KV ${gbs(c.kv.bytes)}` },
    { kind: "work", bytes: c.workspace + c.runtime + c.vision, label: `Workspace ${gbs(c.workspace + c.runtime + c.vision)}` },
    { kind: "experts", bytes: c.experts.bytes, label: `Experts ${pct(c.experts.count, all)}` },
    { kind: "reserve", bytes: c.reserve, label: `Kept free ${gbs(c.reserve)}` },
  ];
  return segs.filter((s) => s.bytes > 0);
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

/** The row's compact view: one thin bar per card, with the verdict's colour on what the start places. */
export function miniBars(a: FitAnswer): string {
  const m = a.memory;
  if (!m) return "";
  return `<span class="fit-bars">${m.cards.map((c) => bar(cardSegs(c, m), c.total, "fit-bar")).join("")}${m.host.experts ? bar(hostSegs(m), Math.max(m.host.available, m.host.total), "fit-bar ram") : ""}</span>`;
}

/** The full split: per card its name, what it uses of its memory, the bar and its legend; then system RAM. */
export function split(a: FitAnswer): string {
  const m = a.memory;
  if (!m) return "";
  const card = (c: CardPlan) => {
    const segs = cardSegs(c, m), left = c.free - c.used - c.reserve;
    const used = left < 0 ? `over by ${gbs(-left)}` : `${gbs(c.used)} of ${gbs(c.total)}`;
    return row(`${esc(cardName(a, c))}${c.role === "peer" ? ", beside the main card" : ""}`, used, segs, c.total);
  };
  const host = m.host;
  const ram = host.total ? row("System RAM", `${gbs(host.total)} of ${gbs(host.available)} free`, hostSegs(m), Math.max(host.available, host.total)) : "";
  return `<div class="fit-split">${m.cards.map(card).join("")}${ram}</div>`;
}

function row(name: string, used: string, segs: Seg[], cap: number): string {
  return `<div class="fit-card"><div class="fit-head"><span>${name}</span><span>${esc(used)}</span></div>${bar(segs, cap, "fit-big")}`
    + `<div class="fit-legend">${segs.map((s) => `<span><i class="fs-${s.kind}"></i>${esc(s.label)}</span>`).join("")}</div></div>`;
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
  const c = m.cards[0], name = cardName(a, c), room = c.free - c.reserve;
  const beside = c.weights + c.workspace + c.runtime + c.vision;
  if (beside > room) return `The model's weights take ${gbs(c.weights)}, more than the ${name} has free (${gbs(room)}).`;
  if (m.host.total > m.host.available) return `The experts left in RAM need ${gbs(m.host.total)}, more than the ${gbs(m.host.available)} of RAM free.`;
  const asked = `${ctxWord(m.context)} context with ${m.kv} KV`;
  if (c.kv.full > room - beside) return `${asked} needs ${gbs(c.kv.full)} of KV cache, more than the ${name} has left.`;
  return `${asked} leaves the ${name} too little room for the experts it must hold.`;
}

export interface Fix { label: string; field: string; value: string }

/** For a start that does not fit: the longest context that does with this KV format, the other formats offered that
 * start at this context, and the card with the most memory when it is not picked. At most three. */
export function fixes(a: FitAnswer, draft: { ctx: number; kv: string; gpu: string }, offered: { kv: string[]; gpus: { value: string; label: string; total: number }[] }): Fix[] {
  const m = a.memory;
  if (!m || m.verdict !== "no") return [];
  const out: Fix[] = [];
  const most = [...offered.gpus].sort((x, y) => y.total - x.total)[0];
  const picked = draft.gpu && draft.gpu !== "all" ? draft.gpu.split(",") : offered.gpus.map((g) => g.value);
  if (most && !picked.includes(most.value)) out.push({ label: `Use the ${most.label}`, field: "gpu", value: most.value });
  const steps = [8192, 16384, 32768, 65536, 131072, 262144, 524288, 1048576];
  const best = steps.filter((n) => n <= longest(m) && n < draft.ctx).pop();
  if (best) out.push({ label: `Use ${ctxWord(best)} context`, field: "ctx", value: String(best) });
  for (const k of offered.kv) {
    if (k && k !== m.kv && (m.largest_context[k]?.starts ?? 0) >= draft.ctx && out.length < 3) out.push({ label: `Switch KV to ${k}`, field: "kv", value: k });
  }
  return out.slice(0, 3);
}
