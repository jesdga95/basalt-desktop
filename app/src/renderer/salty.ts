// Salty: the console's prompt and its three read-only tools, run against the machine's loaded model. live_state is built
// from the state frame plus /api/salty/config; search_docs and read_doc ask the Manager, which reads Basalt's own docs.
import type { ChatMessage, ToolCall } from "../shared/api";
import type { StateFrame } from "./store";

export const SALTY_PROMPT = [
  "You are Salty, the assistant built into Basalt Desktop. Basalt is an LLM inference server.",
  "Be friendly and a little playful, without emoji.",
  "Use your tools. Call live_state before answering anything about this server, its model or its speed. Call search_docs and read_doc before explaining a feature or suggesting configuration, and do not answer those from memory.",
  "Suggest config changes as one JSON code block holding the model's entry as it appears in the config file's \"models\" array: its \"alias\" and only the keys to change, such as {\"alias\": \"<alias from the config>\", \"<key>\": <value>}. A null value removes a key; a new model also needs \"model\", the pack file's path. The app offers that block as a config diff. Use only keys you saw in the docs or in the server's config file and command line, which live_state shows.",
  "If the tools do not show it, say you do not know.",
  "For questions about yourself, the chat, the Benchmark or the Requests page, read console.md.",
  "You get at most 6 rounds of tool calls per question. Plan them: call several tools in one round when you can. When the budget runs out you will be told, and then you answer from what you have.",
  "Keep answers short."].join("\n\n");

export const SALTY_TOOLS = [
  { type: "function", function: { name: "live_state", description: "The live state of this server: version, GPUs and VRAM, every configured model with its status, cards, slots, own decode speed and recent requests, the model the chat talks to, the shown model's context, slots, decode and prefill speed, last prompt and expert tier shares, and the whole config file and command line the server was started with.", parameters: { type: "object", properties: {} } } },
  { type: "function", function: { name: "search_docs", description: "Search Basalt's documentation. Returns the top sections as path#heading with a short snippet.", parameters: { type: "object", properties: { query: { type: "string", description: "Words to search for" } }, required: ["query"] } } },
  { type: "function", function: { name: "read_doc", description: "Read one documentation page, or only the section under a heading.", parameters: { type: "object", properties: { path: { type: "string", description: "Page path relative to docs/, for example configuration/gpus.md" }, section: { type: "string", description: "Heading text of one section" } }, required: ["path"] } } }];
export const SALTY_MAX_ROUNDS = 6;
export const SALTY_LAST_ROUND = "Tool budget used up. Answer the question now from the tool results above, without calling any tools. If something is still unknown, say so.";

/** A turn as the drawer keeps it: assistant turns carry their reasoning, tool calls and stats beside the OpenAI fields. */
export interface Turn extends ChatMessage {
  reasoning?: string;
  error?: string;
  stopped?: boolean;
  stats?: string;
  /** Book mode: the docs sections found for the question, shown as a list instead of text. */
  hits?: DocHit[];
  query?: string;
  /** Drawn on its own, not folded into the answer before it: book-mode lists and opened docs sections. */
  alone?: boolean;
}

/** The conversation as sent: the system prompt, then every turn; a call without all its results goes as plain text. */
export function messages(turns: Turn[], salty: boolean): ChatMessage[] {
  const out: ChatMessage[] = salty ? [{ role: "system", content: SALTY_PROMPT }] : [];
  let allowed: Set<string> | null = null;
  turns.forEach((m, i) => {
    if (m.role === "user") { allowed = null; out.push({ role: "user", content: m.content }); return; }
    if (m.role === "assistant") {
      const calls = m.tool_calls || [];
      const got = new Set<string>();
      for (let j = i + 1; j < turns.length && turns[j].role === "tool"; j++) got.add(turns[j].tool_call_id || "");
      if (salty && calls.length && calls.every((c) => got.has(c.id))) {
        out.push({ role: "assistant", content: m.content || "", tool_calls: calls.map((c) => ({ id: c.id, type: "function", function: { ...c.function } })) });
        allowed = new Set(calls.map((c) => c.id));
      } else {
        allowed = null;
        if (!(calls.length && !m.content)) out.push({ role: "assistant", content: m.content || "" });
      }
      return;
    }
    if (m.role === "tool" && salty && allowed?.has(m.tool_call_id || "")) {
      out.push({ role: "tool", tool_call_id: m.tool_call_id, content: m.content });
      allowed.delete(m.tool_call_id || "");
    }
  });
  return out;
}

interface CallDelta { index?: number; id?: string; function?: { name?: string; arguments?: string } }

/** Streamed tool calls arrive in pieces keyed by index: the id and name once, the arguments in fragments. */
export function toolDeltas(acc: ToolCall[], parts: CallDelta[] | undefined): ToolCall[] {
  for (const p of parts || []) {
    const i = Number.isInteger(p.index) ? (p.index as number) : 0;
    const e = acc[i] || (acc[i] = { id: "", type: "function", function: { name: "", arguments: "" } });
    if (p.id) e.id = p.id;
    if (p.function?.name && !e.function.name) e.function.name = p.function.name;
    if (p.function?.arguments) e.function.arguments += p.function.arguments;
  }
  return acc;
}

export const calls = (acc: ToolCall[]): ToolCall[] => acc.filter(Boolean).map((c, i) => ({ ...c, id: c.id || `call_${i}` }));

export function toolArgs(c: ToolCall): Record<string, unknown> | null {
  try {
    const a = JSON.parse(c.function.arguments || "{}");
    return a && typeof a === "object" ? a : {};
  } catch {
    return null;
  }
}

/** What one streamed round returned. */
export interface Round { finish: string; calls: ToolCall[] }

/** The tool loop: stream a round; while it ends in tool calls, run them and ask again, at most SALTY_MAX_ROUNDS rounds. */
export async function run(opts: {
  turns: Turn[];
  salty: boolean;
  stream: (m: Turn, sent: ChatMessage[], last: boolean) => Promise<Round>;
  exec: (c: ToolCall) => Promise<string>;
  changed: () => void;
}): Promise<"done" | "stopped" | "capped"> {
  const { turns, salty } = opts;
  for (let round = 0; ; round++) {
    const m: Turn = { role: "assistant", content: "", reasoning: "" };
    turns.push(m);
    const last = salty && round >= SALTY_MAX_ROUNDS;
    const sent = messages(turns.slice(0, -1), salty);
    if (last) sent.push({ role: "system", content: SALTY_LAST_ROUND });
    let res: Round;
    try {
      res = await opts.stream(m, sent, last);
    } catch (e) {
      if ((e as Error).name === "AbortError") m.stopped = true;
      else m.error = (e as Error).message || String(e);
      return "stopped";
    }
    const cs = salty && res.finish === "tool_calls" ? res.calls : [];
    if (!cs.length) return "done";
    if (last) { m.error = "Salty kept calling tools after the budget ran out."; return "capped"; }
    m.tool_calls = cs;
    for (const c of cs) {
      let content: string;
      try { content = await opts.exec(c); } catch (e) { content = `Error: ${(e as Error).message || e}`; }
      turns.push({ role: "tool", tool_call_id: c.id, content });
      opts.changed();
    }
  }
}

const ok = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);
const okp = (v: unknown): v is number => ok(v) && v > 0;
const txt = (v: unknown): string => (typeof v === "string" && v.trim() && v !== "undefined" && v !== "null" ? v.trim() : "");

function modelStatus(m: StateFrame): string {
  const s = m.status || {}, val = txt(s.value);
  if (val !== "loading" && ok(m.parked_mib)) return `parked in RAM${okp(m.parked_mib) ? ` (${(m.parked_mib / 1024).toFixed(1)} GiB)` : ""}`;
  if (val === "loaded" && m.asleep === true) return "asleep";
  if (val === "failed") return `failed${txt(s.error) ? ` (${String(s.error).slice(0, 160)})` : ""}`;
  return val || "unknown";
}

/** The live-state text the model reads: the console's snapshot of the state frame. */
export function snapshot(M: StateFrame | null, chat: string, time: string): string {
  const L = [`Live server state (as of ${time})`];
  if (!M) return [...L, "The engine is not running."].join("\n");
  const eng = M.engine || {}, live = M.live || {}, best = M.best || {}, hw = M.hardware || {}, st = M.hardware_static || {};
  const reqs: StateFrame[] = Array.isArray(M.requests) ? M.requests : [], r = reqs[0];
  const ver = [txt(String(eng.version ?? "")), eng.commit && eng.commit !== "unknown" ? `commit ${eng.commit}` : ""].filter(Boolean).join(", ");
  if (ver) L.push(`Basalt: ${ver}`);
  const names: string[] = (st.gpus || []).map((g: StateFrame) => txt(g?.name).replace(/^NVIDIA\s+/i, "").replace(/^GeForce\s+/i, ""));
  const gib = (b: number) => (b / 1024 ** 3).toFixed(1);
  const gp = (hw.gpus || []).map((g: StateFrame, i: number) => {
    const nm = `${ok(g.index) ? `GPU ${g.index} ` : ""}${names[i] || "GPU"}`;
    const parts = g.vram_parts ? [ok(g.vram_parts.experts) && `experts ${gib(g.vram_parts.experts)}`, ok(g.vram_parts.kv) && `KV cache ${gib(g.vram_parts.kv)}`].filter(Boolean).join(", ") : "";
    return okp(g.mem_total) && ok(g.mem_used) ? `${nm} (${gib(g.mem_used)} of ${gib(g.mem_total)} GiB VRAM used${parts ? `, of which ${parts} GiB` : ""})` : nm;
  });
  if (gp.length) L.push(`GPUs (${gp.length}): ${gp.join("; ")}`);
  if (chat) L.push(`The chat talks to: ${chat}`);
  const models: StateFrame[] = (Array.isArray(M.models) ? M.models : []).filter((m: StateFrame) => txt(m?.id));
  const others = models.filter((m) => m.id !== eng.model);
  if (others.length) L.push("Other configured models:", ...others.map((m) => `- ${m.id}: ${modelStatus(m)}${okp(m.context_length) ? `, context ${m.context_length}` : ""}`));
  if (txt(eng.model)) L.push(`Loaded model: ${eng.model}${txt(eng.quant) ? ` (${eng.quant})` : ""}`);
  const sl = live.slots || {};
  const busy = Array.isArray(M.slots) ? M.slots.filter((x: StateFrame) => x?.is_processing).length : ok(sl.active) ? sl.active : null;
  const ctx = [okp(eng.max_context) && `context ${eng.max_context} tokens`, okp(sl.total) && `${sl.total} slot${sl.total === 1 ? "" : "s"}${ok(busy) ? ` (${busy} busy)` : ""}`].filter(Boolean);
  if (ctx.length) L.push(`Context and slots: ${ctx.join(", ")}`);
  const real = (x: StateFrame) => x && x.prompt_ms > 0 && (x.prompt_tokens || 0) - (x.reused || 0) >= 512;
  const rate = (x: StateFrame) => ((x.prompt_tokens || 0) - (x.reused || 0)) / (x.prompt_ms / 1000);
  const rates = (lab: string, now: unknown, top: unknown, d: number) => {
    const p = [okp(now) && `recent ${now.toFixed(d)} tok/s`, okp(top) && `best ${top.toFixed(d)} tok/s`].filter(Boolean);
    if (p.length) L.push(`${lab}: ${p.join(", ")}`);
  };
  rates("Decode", okp(live.tok_s) ? live.tok_s : r?.decode_tok_s, best.decode?.tok_s, 1);
  const rp = reqs.find(real);
  rates("Prefill", okp(live.prefill_tok_s_mean) && live.state === "reading" ? live.prefill_tok_s_mean : rp ? rate(rp) : null, best.prefill?.tok_s, 0);
  if (r && okp(r.prompt_tokens)) L.push(`Last prompt: ${r.prompt_tokens} tokens${ok(r.reused) ? `, ${Math.round((r.reused / r.prompt_tokens) * 100)}% cached` : ""}`);
  const t = tiers(M);
  if (t) {
    const p = [`VRAM ${t.vram.toFixed(0)}%`, ok(t.peer) && `peer card ${t.peer.toFixed(0)}%`, `CPU/RAM ${t.cpu.toFixed(0)}%`, okp(t.ssd) && `SSD ${t.ssd.toFixed(0)}%`].filter(Boolean);
    L.push(`Expert lookups of the last request: ${p.join(", ")}`);
  }
  return L.join("\n");
}

/** The expert tiers of the last request in percent, as the console's legend reckons them; null for a dense model. */
export function tiers(M: StateFrame): { vram: number; peer: number | null; cpu: number; ssd: number | null } | null {
  const eng = M.engine || {}, r = (M.requests || [])[0];
  if (M.experts_map?.kind === "weights") return null;
  const resident = !eng.spill && okp(eng.expert_slots) && okp(eng.expert_total) && eng.expert_slots >= eng.expert_total;
  const peer = r && ok(r.pcie_share) ? r.pcie_share : null, hit = resident ? 1 : r && ok(r.hit_rate) ? r.hit_rate : null;
  if (hit == null) return null;
  const ssd = eng.spill && r && ok(r.ssd_share) ? r.ssd_share : 0;
  return { vram: hit * (1 - (peer || 0)) * 100, peer: peer == null ? null : peer * 100, cpu: Math.max(0, (1 - hit) * (1 - (peer || 0)) - ssd) * 100, ssd: eng.spill ? ssd * 100 : null };
}

/** live_state's answer: the snapshot, the config file as written and the command line from /api/salty/config. */
export function liveState(snap: string, cfg: StateFrame): string {
  const word = (w: string) => (/[\s"']/.test(w) ? JSON.stringify(w) : w);
  const cli = Array.isArray(cfg.command_line) ? `Command line: ${cfg.command_line.length ? cfg.command_line.map((w: unknown) => word(String(w))).join(" ") : "(no flags)"}` : "";
  const c = cfg.config && typeof cfg.config === "object" ? `Config file${txt(cfg.config_path) ? ` ${cfg.config_path}` : ""}, as written:\n${JSON.stringify(cfg.config)}`
    : cli ? "Started without a config file." : `Server settings: not available (${txt(cfg.error) || "unknown"})`;
  return [snap, c, cli].filter(Boolean).join("\n\n");
}

export interface DocHit { path: string; heading: string; snippet: string }
/** A docs snippet as one plain line: no table pipes, code ticks or emphasis marks, up to the first sentence end. */
export function plainLine(snippet: string): string {
  const t = snippet.replace(/^\.\.\./, "").replace(/\|\s*-{3,}\s*/g, " ").replace(/[|`*_#>]/g, " ").replace(/\s+/g, " ").trim();
  const end = t.search(/[.!?](\s|$)/);
  return end >= 12 ? t.slice(0, end + 1) : t;
}

/** The section whose heading shares the most words with the question, when one shares at least one. */
export function bestHeading(q: string, hits: DocHit[]): DocHit | null {
  const words = new Set(q.toLowerCase().split(/\W+/).filter((w) => w.length > 2));
  let best: DocHit | null = null, score = 0;
  for (const h of hits) {
    const n = h.heading.toLowerCase().split(/\W+/).filter((w) => words.has(w)).length;
    if (n > score) { best = h; score = n; }
  }
  return best;
}

export const searchText = (r: { results?: DocHit[] }): string =>
  r?.results?.length ? r.results.map((x) => `${x.path}#${x.heading}\n${x.snippet}`).join("\n\n") : "No matching documentation sections.";

/** A tool call in one line for the drawer: its name and its argument. */
export function callLine(c: ToolCall): string {
  const a = toolArgs(c) || {};
  if (c.function.name === "search_docs") return `"${String(a.query ?? "")}"`;
  if (c.function.name === "read_doc") return [a.path, a.section].filter(Boolean).join(" · ");
  return "";
}
