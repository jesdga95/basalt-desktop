// Where a machine opens when the app connects to it.
import type { SetupState } from "./store";
import type { Page } from "./views/view";

/**
 * A machine with no engine, or one whose setup is running or has failed, opens the first-run screens (progress, Try
 * again). One with an engine but no model and no setup in flight (nothing yet, or an engine-only setup that finished)
 * opens the Models page, to pick or download a model. Otherwise it opens the chat when the engine runs, else Engine.
 * The Manager keeps the setup state in memory only, so after it restarts the setup reads as idle.
 */
export function startPage(engine: string | null | undefined, configured: boolean, setup: SetupState | null, running: boolean): Page {
  if (!engine) return "first";
  if (configured) return running ? "chat" : "engine";
  const s = setup?.state ?? "idle";
  if (s === "idle" || (s === "done" && setup?.engine_only)) return "models";
  return "first";
}
