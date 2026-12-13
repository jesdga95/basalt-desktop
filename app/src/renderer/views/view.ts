// What a page is, and the shell functions pages call (bound once by the entry point, so pages do not import it).
import type { Convo } from "../convo";
import { errText } from "../dom";

export type Page = "first" | "chat" | "models" | "engine" | "machines" | "settings";

export interface View {
  el: HTMLElement;
  mount?(arg?: unknown): void;
  /** The store changed: `why` is the stream message type, "stream" or "config". */
  update(why: string): void;
  unmount?(): void;
  /** The footer's markup, or null for the shared one. */
  foot?(): string | null;
}

export interface Shell {
  go(p: Page, arg?: unknown): void;
  toast(message: string): void;
  selectMachine(id: string): Promise<void>;
  loadMachines(): Promise<void>;
  refreshServer(): Promise<void>;
  /** Open the Salty drawer and return its conversation. */
  salty(): Convo;
}

export let shell: Shell;
export const bindShell = (s: Shell): void => { shell = s; };

/** Run a Manager call from a button: an error becomes a toast. */
export async function act<T>(fn: () => Promise<T>): Promise<T | undefined> {
  try {
    return await fn();
  } catch (e) {
    shell.toast(errText(e));
    return undefined;
  }
}

export function page(cls: string, markup = ""): HTMLElement {
  const el = document.createElement("div");
  el.className = cls;
  el.innerHTML = markup;
  return el;
}
