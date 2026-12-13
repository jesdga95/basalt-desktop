// How long a model thinks before it answers. The levels are the engine's: the loaded model's row in the state frame
// carries `reasoning.supported_efforts` (OpenRouter's shape: highest first, `none` last), and the picker offers Off
// first, then those tiers from the lowest to the highest. A tier goes as `reasoning_effort` by its name, Off as
// `enable_thinking: false`. A model that reports no tiers gets Off and On. A chat starts on the last level picked; before
// any pick it sends nothing (the template's default).
import type { StateFrame } from "./store";

export interface Level { id: string; name: string; says: string }
/** What the agent sends the engine for a picked level: off, on (no tiers), or a tier by name. */
export type Think = "off" | "on" | { effort: string };

/** Every tier the engine may report, lowest first, with its label and line. */
const TIERS: Level[] = [
  { id: "minimal", name: "Minimal", says: "Thinks briefly" },
  { id: "low", name: "Low", says: "Thinks briefly" },
  { id: "medium", name: "Medium", says: "Thinks it through" },
  { id: "high", name: "High", says: "Thinks hard" },
  { id: "xhigh", name: "Extra high", says: "Thinks longest" },
  { id: "max", name: "Max", says: "Thinks longest" },
];
const OFF: Level = { id: "off", name: "Off", says: "Answers straight away" };
const ON: Level = { id: "on", name: "On", says: "Thinks before it answers" };

/** The tiers the engine reports for a model: its row's `reasoning.supported_efforts`, without `none`. */
export function efforts(model: string, frame: StateFrame | null): string[] {
  const row = ((frame?.models || []) as StateFrame[]).find((m) => m.id === model);
  const e = row?.reasoning?.supported_efforts;
  return Array.isArray(e) ? e.map(String).filter((x) => x !== "none") : [];
}

/** Whether the engine reports image input for a model: its row's `architecture.input_modalities` lists "image". */
export function takesImages(model: string, frame: StateFrame | null): boolean {
  const row = ((frame?.models || []) as StateFrame[]).find((m) => m.id === model);
  const m = row?.architecture?.input_modalities;
  return Array.isArray(m) && m.includes("image");
}

/** The levels the picker offers: Off, then the reported tiers from the lowest; Off and On when none are reported;
 * null without a model. */
export function levels(model: string, frame: StateFrame | null): Level[] | null {
  if (!model) return null;
  const e = efforts(model, frame);
  const tiers = TIERS.filter((t) => e.includes(t.id));
  return tiers.length ? [OFF, ...tiers] : [OFF, ON];
}

/** A picked level as the model can take it: the same id when it offers it, else "" (the template's default). */
export function fit(model: string, frame: StateFrame | null, id: string): string {
  return id && levels(model, frame)?.some((l) => l.id === id) ? id : "";
}

/** What to send for a level on this model; undefined sends nothing, so the template's default holds. */
export function think(model: string, frame: StateFrame | null, id: string): Think | undefined {
  const l = fit(model, frame, id);
  if (!l) return undefined;
  if (l === "off" || l === "on") return l;
  return { effort: l };
}

/** The level a chat picked; before it picks one, the last level picked in any chat, so a new chat keeps it. */
export function chatLevel(chat: string | null): string {
  return (chat && localStorage.getItem(`think:${chat}`)) || localStorage.getItem("think:last") || "";
}
export function rememberLevel(chat: string | null, id: string): void {
  localStorage.setItem("think:last", id);
  if (chat) localStorage.setItem(`think:${chat}`, id);
}
