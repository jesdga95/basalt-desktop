// How long a model thinks before it answers: Off, or a level. A model with its own effort levels (Inkling 2, ERNIE 5.5) is
// sent its own level by name in `reasoning_effort`; every other model gets a thinking budget in tokens. Off is
// `enable_thinking: false`. The engine's fields are in Basalt's docs/configuration/sampling.md.

/** The thinking budget of each level, in tokens, for models without levels of their own. */
export const BUDGETS = { low: 1024, medium: 4096, high: 16384 } as const;

export interface Level { id: string; name: string; says: string }
/** What the agent sends the engine for a level: off, a native effort, or a budget. */
export type Think = "off" | { effort: string } | { budget: number };

const OFF: Level = { id: "off", name: "Off", says: "Answers straight away" };
const k = (n: number): string => `${n / 1024}K`;
const BUDGETED: Level[] = [
  OFF,
  { id: "low", name: "Low", says: `Thinks briefly, up to ${k(BUDGETS.low)} tokens` },
  { id: "medium", name: "Medium", says: `Thinks it through, up to ${k(BUDGETS.medium)} tokens` },
  { id: "high", name: "High", says: `Thinks hard, up to ${k(BUDGETS.high)} tokens` },
];
/** Models whose template has effort levels of its own, matched on the loaded model's name, with those levels. */
const NATIVE: { match: RegExp; levels: Level[] }[] = [
  { match: /inkling/i, levels: [OFF,
    { id: "minimal", name: "Minimal", says: "A short look before it answers" },
    { id: "low", name: "Low", says: "Thinks briefly" },
    { id: "medium", name: "Medium", says: "Thinks it through" },
    { id: "high", name: "High", says: "Thinks hard; the model's default" },
    { id: "max", name: "Max", says: "Thinks as long as it needs" }] },
  { match: /ernie/i, levels: [OFF,
    { id: "low", name: "Low", says: "Thinks briefly" },
    { id: "medium", name: "Medium", says: "Thinks it through" },
    { id: "high", name: "High", says: "Thinks hard" },
    { id: "max", name: "Max", says: "Thinks as long as it needs" }] },
];
/** Models that do not think; they get no picker. Every Basalt model thinks today. */
const NO_THINKING: RegExp[] = [];

/** The levels the picker offers for a model, or null when it does not think (no picker). */
export function levels(model: string): Level[] | null {
  if (!model || NO_THINKING.some((r) => r.test(model))) return null;
  return NATIVE.find((n) => n.match.test(model))?.levels ?? BUDGETED;
}

/** A level as the model can take it: the same id when it offers it, else the nearest of its own. */
export function fit(model: string, id: string): string {
  const ls = levels(model);
  if (!ls) return "off";
  if (ls.some((l) => l.id === id)) return id;
  return ls.some((l) => l.id === "medium") ? "medium" : ls[Math.floor(ls.length / 2)].id;
}

/** What to send for a level on this model. */
export function think(model: string, id: string): Think {
  const l = fit(model, id);
  if (l === "off") return "off";
  if (NATIVE.some((n) => n.match.test(model))) return { effort: l };
  return { budget: BUDGETS[l as keyof typeof BUDGETS] ?? BUDGETS.medium };
}

/** The level a chat uses: its own, else the last one picked anywhere, else Medium. */
export function chatLevel(chat: string | null): string {
  return (chat && localStorage.getItem(`think:${chat}`)) || localStorage.getItem("think:last") || "medium";
}
export function rememberLevel(chat: string | null, id: string): void {
  localStorage.setItem("think:last", id);
  if (chat) localStorage.setItem(`think:${chat}`, id);
}
