// A list of steps that updates in place: every row is made once, and a report only changes its own row's state and
// text (pending, running with the hex loader, done with a check, failed with a cross). Nothing is redrawn, so a page
// that holds the list keeps its scroll position, focus and animations while the work goes on.
import type { InstallProgress } from "../shared/api";
import { esc, hexLoad, ic } from "./dom";

export type StepState = "pending" | "running" | "done" | "failed";

const HEX = "M5 0.3l4.5 2.6v5.2L5 10.7 0.5 8.1V2.9z";
const mark = (s: StepState): string =>
  s === "running" ? hexLoad(13) : s === "done" ? ic("check") : s === "failed" ? ic("x")
    : `<svg class="hl idle" width="13" height="14" viewBox="-0.5 -0.5 11 12" aria-hidden="true"><path class="base" d="${HEX}"/></svg>`;

export interface Steps {
  /** Apply one report from the installer: it adds the plan's rows on first sight and moves its own row's state. */
  report(p: InstallProgress): void;
  /** The work ended with an error: the row that was running is the one that failed. */
  fail(): void;
  /** The work ended well: every row is done. */
  finish(): void;
  /** Remove every row, for a new run. */
  clear(): void;
}

/** Make the list inside `root` (an `<ol>`); `first` are the rows known before the first report. */
export function steps(root: HTMLElement, first: string[] = []): Steps {
  const rows = new Map<string, HTMLElement>();
  const state = (name: string): StepState => (rows.get(name)?.dataset.state as StepState) ?? "pending";
  const row = (name: string): HTMLElement => {
    let li = rows.get(name);
    if (!li) {
      li = document.createElement("li");
      li.className = "step";
      li.dataset.step = name;
      li.dataset.state = "";
      li.innerHTML = `<span class="mk"></span><span class="nm">${esc(name)}</span><span class="out"></span>`;
      root.append(li);
      rows.set(name, li);
      set(name, "pending");
    }
    return li;
  };
  const set = (name: string, s: StepState, out?: string): void => {
    const li = row(name);
    // the mark is replaced only when the state changes, so the loader's animation never restarts
    if (li.dataset.state !== s) {
      li.dataset.state = s;
      li.querySelector(".mk")!.innerHTML = mark(s);
    }
    if (out !== undefined) {
      const o = li.querySelector<HTMLElement>(".out")!;
      if (o.textContent !== out) o.textContent = out;
    }
  };
  const all = (): string[] => [...rows.keys()];
  first.forEach(row);
  return {
    report(p) {
      // the plan arrives once and sets the rows to come, after the ones already shown
      p.plan?.forEach(row);
      set(p.step, p.done ? "done" : "running", p.output);
    },
    fail() {
      const running = all().find((n) => state(n) === "running");
      if (running) set(running, "failed");
    },
    finish() { all().forEach((n) => state(n) !== "done" && set(n, "done")); },
    clear() { rows.clear(); root.replaceChildren(); first.forEach(row); },
  };
}
