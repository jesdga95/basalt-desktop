// The benchmark the Basalt server's dashboard runs (serve/web/bench.js), against the box's engine through the Manager:
// the rig's four fixtures in their fixed order (conv, struct, prose, prefill; the drafter's proposal width carries state
// across requests, so a reordered or single-fixture run is not comparable), the same payloads, filler and figures. The
// result is drawn as the dashboard's shareable card (card.ts) in the dialog, as a lightbox with Copy image and Save.
import type { StateFrame } from "./store";

export const BENCH_ORDER = ["conv", "struct", "prose", "prefill"] as const;
export type Fixture = (typeof BENCH_ORDER)[number];
export const BENCH_PROMPTS: Record<Exclude<Fixture, "prefill">, string> = {
  conv: "Explain how a B-tree differs from an LSM tree, with a worked example of each. About 600 words.",
  struct: 'Output a JSON array of 200 objects, no prose, no fence. Keys in order: "id" (1..200), "name" ("item_"+id), "category" (cycle alpha,beta,gamma,delta), "value" (id*7), "active" (true if id even), "tags" (["t1","t2"]). Start with [ end with ].',
  prose: "Write an essay on the Odyssey.",
};
export const BENCH_PARAMS: Record<Exclude<Fixture, "prefill">, [number, number]> = { conv: [1200, 0.6], struct: [8192, 0], prose: [1200, 0.6] };
const BENCH_FILLER_CHARS = 32700; // ~16.7k Qwen tokens, the size bench.sh reads from /etc/services

export const benchPayload = (id: Exclude<Fixture, "prefill">, model: string) => ({ model, messages: [{ role: "user", content: BENCH_PROMPTS[id] }],
  max_tokens: BENCH_PARAMS[id][0], temperature: BENCH_PARAMS[id][1], chat_template_kwargs: { enable_thinking: false } });

/** The prefill filler: a seeded stand-in for /etc/services (names, port/proto, a short comment), the same text on every
 * machine and the same as the dashboard's. */
export function benchFiller(chars = BENCH_FILLER_CHARS): string {
  let a = 20260910;
  const rnd = () => { a |= 0; a = a + 0x6D2B79F5 | 0; let t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; };
  const pick = <T>(l: T[]): T => l[Math.floor(rnd() * l.length)];
  const syl = ["ba", "ko", "ne", "tri", "su", "mx", "dh", "ra", "qu", "li", "vo", "ze", "pro", "net", "sync", "dat", "mon", "gw", "ssl", "rpc", "ftp", "smt", "ldap", "ntp", "x11"];
  const words = ["service", "gateway", "remote", "control", "protocol", "server", "agent", "daemon", "transfer", "session", "monitor", "relay", "name", "mail", "port", "bridge", "access", "message", "registry", "channel"];
  let out = "";
  while (out.length < chars) {
    let name = ""; for (let i = 0, n = 3 + Math.floor(rnd() * 3); i < n; i++) name += pick(syl);
    const port = 1 + Math.floor(rnd() * 65535), proto = rnd() < .5 ? "tcp" : "udp";
    out += `${name}\t\t${port}/${proto}\t\t# ${pick(words)}${rnd() < .5 ? " " + pick(words) : ""}\n`;
  }
  return out.slice(0, chars);
}
export const benchPrefillPayload = (model: string, nonce: number) => ({ model, messages: [{ role: "user",
  content: `Document ${nonce}:\n` + benchFiller() + "\n\nIn one sentence, what is this document?" }],
  max_tokens: 32, temperature: 0, chat_template_kwargs: { enable_thinking: false } });
export const benchBody = (id: Fixture, model: string, nonce: number) => (id === "prefill" ? benchPrefillPayload(model, nonce) : benchPayload(id, model));

/** Tokens per verify pass (accepted drafts plus the target's own) and the acceptance; null without draft counters. */
export function benchSpec(n: number, draftN: number, accepted: number): { acc: number; len: number } | null {
  if (!(draftN > 0) || !(n > accepted)) return null;
  return { acc: 100 * accepted / draftN, len: n / (n - accepted) };
}
interface Timings { n: number; tps: number; promptN: number; promptTps: number; draftN: number; accepted: number; spec: { acc: number; len: number } | null; est: boolean }
/** One response's figures: the server's `timings` when it has them; per field, else usage over the wall clock (estimated). */
export function benchTimings(resp: StateFrame | null, wallMs: number): Timings | null {
  const t = (resp && resp.timings) || {}, u = (resp && resp.usage) || {}, ok = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v > 0, s = wallMs / 1000;
  let est = false;
  const take = (v: unknown, fb: number) => { if (ok(v)) return v; est = true; return fb; };
  const n = ok(t.predicted_n) ? t.predicted_n : ok(u.completion_tokens) ? u.completion_tokens : 0;
  const promptN = ok(t.prompt_n) ? t.prompt_n : ok(u.prompt_tokens) ? u.prompt_tokens : 0;
  if (!n && !promptN) return null;
  const tps = take(t.predicted_per_second, n && s > 0 ? n / s : 0), promptTps = take(t.prompt_per_second, promptN && s > 0 ? promptN / s : 0);
  const dn = ok(t.draft_n) ? t.draft_n : 0, da = typeof t.draft_n_accepted === "number" ? t.draft_n_accepted : 0;
  return { n, tps, promptN, promptTps, draftN: dn, accepted: da, spec: benchSpec(n, dn, da), est: est || !resp?.timings };
}
export interface Row { tps: number; n: number; acc?: number | null; len?: number | null; est: boolean }
/** What a fixture keeps: generation rows read decode, prefill reads the prompt rate. */
export const benchRow = (id: Fixture, T: Timings): Row => (id === "prefill" ? { tps: T.promptTps, n: T.promptN, est: T.est }
  : { tps: T.tps, n: T.n, acc: T.spec ? T.spec.acc : null, len: T.spec ? T.spec.len : null, est: T.est });

const shortGpu = (s: unknown) => String(s || "").replace(/^NVIDIA\s+/i, "").replace(/^GeForce\s+/i, "");
const shortCpu = (s: unknown) => String(s || "").replace(/\((R|TM)\)/gi, "").replace(/\s+\d+-Core Processor$/i, "")
  .replace(/\s+CPU\s+@.*$/i, "").replace(/\s+Processor$/i, "").replace(/\s+/g, " ").trim();
const buildOf = (e: StateFrame) => [e.version ? (/^v/.test(String(e.version)) ? String(e.version) : `v${e.version}`) : "",
  e.commit && e.commit !== "unknown" ? String(e.commit) : ""].filter(Boolean).join(" · ");
const isNum = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

export interface Rig { model: string; ready: boolean; busy: boolean; gpu: string; cpu: string; build: string }
/** What the card shows, read from the engine's state frame as the dashboard's rig() reads it. */
export function rig(M: StateFrame | null): Rig {
  const st = (M && M.hardware_static) || {}, hw = (M && M.hardware) || {}, live = (M && M.live) || {}, eng = (M && M.engine) || {};
  const gpu = ((st.gpus || []) as StateFrame[]).map((g) => shortGpu(g.name)).filter(Boolean).join(" + ");
  const ram = isNum(hw.ram_total) && hw.ram_total > 0 ? `${Math.round(hw.ram_total / 1024 ** 3)} GB RAM` : "";
  const cpu = [shortCpu(st.cpu_name), ram].filter(Boolean).join("  /  ");
  const m = M && ((M.models || []) as StateFrame[]).find((x) => x.status?.value === "loaded" && !x.asleep);
  const busy = live.state === "reading" || live.state === "generating" || live.state === "loading" || live.queued > 0 || ((live.slots || {}).active || 0) > 0;
  return { model: m ? m.id : "", ready: !!m && live.state !== "asleep", busy, gpu, cpu, build: buildOf(eng) };
}

export interface Result { model: string; gpu: string; cpu: string; build: string; rows: Partial<Record<Fixture, Row>>; at: number }

export const LABEL: Record<Fixture, string> = { conv: "Conversation", struct: "Structured JSON", prose: "Prose", prefill: "Prefill (16K)" };
/** Both renderers use the same requests, clock fallback and measurements. */
export async function measure(id: Fixture, model: string, send: (body: ReturnType<typeof benchBody>) => Promise<StateFrame>): Promise<Row> {
  const t0 = performance.now();
  const j = await send(benchBody(id, model, Date.now()));
  const timings = benchTimings(j, performance.now() - t0);
  if (!timings) throw new Error("the engine answered with no tokens");
  return benchRow(id, timings);
}
