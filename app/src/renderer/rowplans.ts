// The engine's plans as the Models page asks for them. The list's rows are planned in the background, one at a time, the
// rows on screen first; each answer goes to its own row. A dialog's plans follow the draft: each new draft drops the ask
// before it, so only the newest draft's answer is drawn.

/** Only the newest of a run of asks is answered: `next` aborts the ask before it, and `current` tells the newest
 * answer from a stale one. */
export class Latest {
  private n = 0;
  private ctl: AbortController | null = null;

  next(): { signal: AbortSignal; current: () => boolean } {
    this.ctl?.abort();
    const ctl = (this.ctl = new AbortController()), n = ++this.n;
    return { signal: ctl.signal, current: () => n === this.n && !ctl.signal.aborted };
  }

  /** No answer after this one is drawn: the dialog closed. */
  stop(): void {
    this.ctl?.abort();
    this.n++;
  }
}

export interface RowPlanner<A> {
  /** The rows' ids in the list's order. */
  order(): string[];
  /** The ids of the rows on screen now. */
  visible(): Set<string>;
  /** The row's plan; rejects only when `signal` aborts it. */
  plan(id: string, signal: AbortSignal): Promise<A>;
  /** One row's answer. */
  answer(id: string, a: A): void;
  /** Every row has its answer. */
  finished(): void;
}

/** The list's plans: one at a time, each time the first row on screen with no answer yet, else the first in the list. */
export class RowPlans<A> {
  readonly done = new Set<string>();
  private running = false;
  private ctl: AbortController | null = null;

  constructor(private readonly p: RowPlanner<A>) {}

  /** The row to plan next, or undefined when every row has its answer. */
  next(): string | undefined {
    const left = this.p.order().filter((id) => !this.done.has(id));
    const shown = this.p.visible();
    return left.find((id) => shown.has(id)) ?? left[0];
  }

  /** Plans every row without an answer; a call while it runs does nothing (the running pass takes new rows too). */
  async run(): Promise<void> {
    if (this.running) return;
    this.running = true;
    try {
      for (let id = this.next(); id !== undefined; id = this.next()) {
        const ctl = (this.ctl = new AbortController());
        let a: A;
        try {
          a = await this.p.plan(id, ctl.signal);
        } catch {
          return;
        }
        if (ctl.signal.aborted) return;
        this.done.add(id);
        this.p.answer(id, a);
      }
      this.p.finished();
    } finally {
      this.running = false;
      this.ctl = null;
    }
  }

  /** The row is planned again on the next pass (its pack or its entry changed). */
  forget(id: string): void {
    this.done.delete(id);
  }

  /** Ends the pass: the page closed. */
  stop(): void {
    this.ctl?.abort();
  }
}
