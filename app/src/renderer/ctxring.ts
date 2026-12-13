// The context ring in the composer: how much of the conversation's room is used, against the point where the agent
// starts shortening old tool results (`compact_at` in the agent's hello, the share of the window).

export interface Ring { frac: number; pct: number; amber: boolean; label: string; tip: string; limit: string }

const k = (n: number): string => (n >= 1000 ? `${(n / 1000).toFixed(1)}K` : String(n));
const kWhole = (n: number): string => (n >= 1000 ? `${Math.round(n / 1000)}K` : String(n));

/** The ring for `used` tokens in a window of `ctx`; `counted` is false when `used` is an estimate; `compactAt` is the
 * agent's share of the window. */
export function ring(used: number, ctx: number, counted: boolean, compactAt: number): Ring {
  const limit = ctx * compactAt, frac = Math.min(1, used / limit);
  return {
    frac,
    pct: Math.round(frac * 100),
    amber: frac > 0.8,
    label: `${Math.round(frac * 100)}%`,
    tip: `${counted ? "" : "About "}${k(used)} of ${kWhole(ctx)} tokens`,
    limit: `Past ${kWhole(Math.round(limit))} tokens (${Math.round(compactAt * 100)}%), the agent shortens old tool results to make room. The ring shows the way to that point.`,
  };
}

let compactAt: number | null = null, asked = false;
/** The agent's compaction point, asked once (again after a failure); null until it is known, `then` runs when it arrives. */
export function agentCompactAt(ask: () => Promise<unknown>, then: () => void): number | null {
  if (!asked) {
    asked = true;
    void ask().then((h) => { const v = (h as { compact_at?: number } | null)?.compact_at; if (typeof v === "number") { compactAt = v; then(); } }).catch(() => { asked = false; });
  }
  return compactAt;
}
