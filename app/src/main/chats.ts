// Conversations kept on this computer: one JSON file per chat under the data folder, listed newest first.
import { randomUUID } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { ChatHit, ChatRecord, ChatSummary } from "../shared/api";

const ID = /^c_[0-9a-f-]{36}$/;

/** What a chat file holds for listing and searching, read again only when the file changes. */
interface Cached { mtime: number; summary: ChatSummary; text: string }

export class ChatStore {
  private readonly dir: string;
  private readonly cache = new Map<string, Cached>();

  constructor(userData: string) {
    this.dir = path.join(userData, "chats");
    mkdirSync(this.dir, { recursive: true });
  }

  private file(id: string): string {
    if (!ID.test(id)) throw new Error(`not a chat id: ${id}`);
    return path.join(this.dir, `${id}.json`);
  }

  /** Every chat, read through the cache: a file is parsed again only when its time changed. */
  private all(): Cached[] {
    const seen = new Set<string>();
    for (const f of readdirSync(this.dir)) {
      if (!f.endsWith(".json")) continue;
      const p = path.join(this.dir, f), mtime = statSync(p).mtimeMs;
      seen.add(f);
      if (this.cache.get(f)?.mtime === mtime) continue;
      const c = JSON.parse(readFileSync(p, "utf8")) as ChatRecord;
      const text = [c.title, ...(c.turns as { role?: string; content?: string }[]).filter((t) => t.role === "user" || t.role === "assistant").map((t) => t.content || "")].join("\n");
      this.cache.set(f, { mtime, summary: { id: c.id, title: c.title, folder: c.folder, updated: c.updated, named: c.named }, text });
    }
    for (const k of [...this.cache.keys()]) if (!seen.has(k)) this.cache.delete(k);
    return [...this.cache.values()].sort((a, b) => b.summary.updated - a.summary.updated);
  }

  list(): ChatSummary[] {
    return this.all().map((c) => c.summary);
  }

  /** Chats whose title or messages hold every word of `q` (case ignored), newest first, with the text around the
   * first match. An empty query lists the newest chats. */
  search(q: string, limit = 30): ChatHit[] {
    const words = q.toLowerCase().split(/\s+/).filter(Boolean);
    const out: ChatHit[] = [];
    for (const c of this.all()) {
      const low = c.text.toLowerCase();
      if (!words.every((w) => low.includes(w))) continue;
      const at = words.length ? low.indexOf(words[0]) : -1;
      const snippet = at < 0 || at < c.summary.title.length ? "" : c.text.slice(Math.max(0, at - 40), at + 80).replace(/\s+/g, " ").trim();
      out.push({ ...c.summary, snippet });
      if (out.length >= limit) break;
    }
    return out;
  }

  get(id: string): ChatRecord {
    return JSON.parse(readFileSync(this.file(id), "utf8")) as ChatRecord;
  }

  /** Save a chat (a new one gets an id); written through a temporary file. */
  put(c: Omit<ChatRecord, "id" | "updated"> & { id?: string }): ChatRecord {
    const rec: ChatRecord = { ...c, id: c.id ?? `c_${randomUUID()}`, updated: Date.now() };
    const f = this.file(rec.id);
    writeFileSync(`${f}.tmp`, JSON.stringify(rec));
    renameSync(`${f}.tmp`, f);
    return rec;
  }

  remove(id: string): void {
    rmSync(this.file(id), { force: true });
  }
}
