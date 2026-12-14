// What a page is, and the shell functions pages call (bound once by the entry point, so pages do not import it).
import type { Convo } from "../convo";
import { errText } from "../dom";
import places from "../../shared/places.json";

export type Page = "first" | "chat" | "models" | "engine" | "machines" | "settings";

export interface View {
  el: HTMLElement;
  mount?(arg?: unknown): void;
  /** The store changed: `why` is the stream message type, "stream" or "config". */
  update(why: string): void;
  unmount?(): void;
}

/** The right panel's three panes; one shows at a time. */
export type Panel = "files" | "changes" | "salty";

/** The places a person can go, by the names the app shows; Salty's prompt is written from the same list. */
export interface Place { id: Page | Panel; kind: "page" | "panel" | "dialog"; name: string; reach: string; says: string }
export const PLACES = places as Place[];

export interface Shell {
  go(p: Page, arg?: unknown): void;
  /** Say something went wrong, or with `ok`, that something was done. */
  toast(message: string, ok?: boolean): void;
  selectMachine(id: string): Promise<void>;
  loadMachines(): Promise<void>;
  refreshServer(): Promise<void>;
  /** Open Salty's panel and return his conversation. */
  salty(): Convo;
  /** Open a pane of the right panel, or close the panel. */
  panel(p: Panel | null): void;
  /** The page on screen and the pane of the right panel that is open, if any. */
  current(): { page: Page; panel: Panel | null };
  /** Redraw the sidebar's chats and the title bar. */
  chrome(): void;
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
