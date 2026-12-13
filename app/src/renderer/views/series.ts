// The engine page's pure helpers: sparklines from the last requests, and a model's name as people say it.
import { num, pos } from "../dom";
import type { StateFrame } from "../store";

/** A sparkline of the last values (oldest first), in the accent colour, spread over the height between their lowest
 * and highest (a flat run sits in the middle); under two points, nothing. */
export function spark(values: unknown, w = 240, h = 28): string {
  const v = (Array.isArray(values) ? values.slice(-20) : []).map((x) => (num(x) && x > 0 ? x : 0));
  const hi = Math.max(...v, 0), lo = Math.min(...v);
  if (v.length < 2 || !hi) return "";
  const y = (x: number) => (hi === lo ? h / 2 : h - 3 - ((x - lo) / (hi - lo)) * (h - 6));
  return `<polyline points="${v.map((x, i) => `${((i / (v.length - 1)) * w).toFixed(1)},${y(x).toFixed(1)}`).join(" ")}" fill="none" stroke="#ff7a3d" stroke-width="1.6" stroke-linejoin="round" vector-effect="non-scaling-stroke"/>`;
}

/** The last requests' speeds, oldest first, for the sparklines: writing (decode) and reading (new prompt tokens a second). */
export function requestSeries(reqs: StateFrame[]): { dec: number[]; pre: number[] } {
  const r = reqs.slice(0, 20).reverse();
  return {
    dec: r.filter((x) => pos(x.decode_tok_s)).map((x) => x.decode_tok_s as number),
    pre: r.filter((x) => pos(x.prompt_ms) && (x.prompt_tokens || 0) - (x.reused || 0) > 0).map((x) => (x.prompt_tokens - (x.reused || 0)) / (x.prompt_ms / 1000)),
  };
}

/** A model file or id as people say it: "Qwen4-35B-A3B-NVFP4.basalt" is "Qwen4 35B A3B". */
export function modelName(s: string): string {
  const base = String(s).split(/[\\/]/).pop() ?? "";
  return base.replace(/\.[a-z0-9]+$/i, "").replace(/[-_.](NVFP4|MXFP\d|FP\d+|BF16|F16|I?Q\d\w*)([-_.].*)?$/i, "").replace(/[-_]+/g, " ").trim();
}

