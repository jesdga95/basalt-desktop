// The context ring in the composer: how much of the conversation's room is used, against the point where the agent
// starts shortening old tool results (COMPACT_AT in agent/src/runloop.rs) when it has one, else against the window.

/** The share of the window the agent lets a conversation fill before it shortens old tool results (runloop.rs). */
export const COMPACT_AT = 0.7;

export interface Ring { frac: number; pct: number; amber: boolean; label: string; tip: string; limit: string }

const k = (n: number): string => (n >= 1000 ? `${(n / 1000).toFixed(1)}K` : String(n));
const kWhole = (n: number): string => (n >= 1000 ? `${Math.round(n / 1000)}K` : String(n));

/** The ring for `used` tokens in a window of `ctx`; `counted` is false when `used` is an estimate. */
export function ring(used: number, ctx: number, counted = true): Ring {
  const limit = ctx * COMPACT_AT, frac = Math.min(1, used / limit);
  return {
    frac,
    pct: Math.round(frac * 100),
    amber: frac > 0.8,
    label: `${Math.round(frac * 100)}%`,
    tip: `${counted ? "" : "About "}${k(used)} of ${kWhole(ctx)} tokens`,
    limit: `Past ${kWhole(Math.round(limit))} tokens (${Math.round(COMPACT_AT * 100)}%), the agent shortens old tool results to make room. The ring shows the way to that point.`,
  };
}
