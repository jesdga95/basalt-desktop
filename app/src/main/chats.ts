// Conversations kept on this computer: one JSON file per chat under the data folder, listed newest first.
import { randomUUID } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { ChatRecord, ChatSummary } from "../shared/api";

const ID = /^c_[0-9a-f-]{36}$/;

export class ChatStore {
  private readonly dir: string;

  constructor(userData: string) {
    this.dir = path.join(userData, "chats");
    mkdirSync(this.dir, { recursive: true });
  }

  private file(id: string): string {
    if (!ID.test(id)) throw new Error(`not a chat id: ${id}`);
    return path.join(this.dir, `${id}.json`);
  }

  list(): ChatSummary[] {
    const out: ChatSummary[] = [];
    for (const f of readdirSync(this.dir)) {
      if (!f.endsWith(".json")) continue;
      const c = JSON.parse(readFileSync(path.join(this.dir, f), "utf8")) as ChatRecord;
      out.push({ id: c.id, title: c.title, folder: c.folder, updated: c.updated });
    }
    return out.sort((a, b) => b.updated - a.updated);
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
