// A conversation's turns as the page draws them. The agent (a Rust binary) owns the loop and sends these as patches;
// this file only names their shape.
import type { ChatMessage } from "../shared/api";
import type { DocHit } from "./salty";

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
  /** A tool turn's short outcome for its row, such as "6 hits" or "exit 0 · 4.2 s". */
  note?: string;
  /** A tool turn waiting for the user: the edit (with its diff) or the command, until approved or denied. */
  pending?: { id: string; kind: "edit" | "run"; path?: string; diff?: string; added?: number; removed?: number; command?: string };
  /** A run step's command, and its output as it comes (the tail, for a long one) and its exit code once it ends. */
  command?: string;
  output?: string;
  exit?: number | null;
  /** An applied edit: the file, its unified diff and the lines it added and removed. */
  edit?: { path: string; diff: string; added: number; removed: number };
  /** Seconds the question took, tool rounds included, on the last turn of its answer. */
  took?: number;
  /** What the user decided on a held action; the held action stays beside it. */
  decided?: "approved" | "denied";
  /** The server's token counts for the round that wrote this turn: the prompt it read and what it wrote. */
  usage?: { prompt: number; completion: number };
  /** A tool result shortened by compaction. */
  compacted?: boolean;
  /** The first reply's speed, drawn large above it: tokens a second, seconds to the first token, tokens written. */
  speed?: { tps: number; ttft: number; n: number; done?: boolean };
  /** Files the user attached to a question: a text file's contents, or an image as a data URL. */
  files?: Attachment[];
}

export interface Attachment { name: string; size: number; text?: string; image?: string }

/** The context the conversation used at its last round, as the server counted it (0 before any round). */
export function usedTokens(turns: Turn[]): number {
  for (let i = turns.length - 1; i >= 0; i--) {
    const u = turns[i].usage;
    if (u) return u.prompt + u.completion;
  }
  return 0;
}
