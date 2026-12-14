// The composer's + menu rows: the server's models (when it has more than one) with a check on the chat's model and each
// one's status hexagon, then Attach files and Agent settings.
import { hs } from "./dom";
import type { PMEntry } from "./popmenu";
import places from "../shared/places.json";

const agentName = places.find((p) => p.id === "agent")?.name ?? "Agent settings";

/** A model row of the engine's state frame. */
export interface ServerModel { id: string; status?: { value?: string } }

const statusOf = (m: ServerModel) => (m.status?.value === "loaded" ? "ready" : m.status?.value === "loading" || m.status?.value === "starting" ? "starting" : "idle");

export function plusEntries(list: ServerModel[], current: string): PMEntry[] {
  const models = list.filter((m) => m.id);
  const section: PMEntry[] = models.length > 1
    ? [{ label: "Model" }, ...models.map((m) => ({ id: `model:${m.id}`, label: m.id, check: m.id === current, end: hs(statusOf(m)) })), { sep: true }]
    : [];
  return [...section, { id: "attach", label: "Attach files", icon: "clip" }, { id: "agent", label: agentName, icon: "sliders" }];
}
