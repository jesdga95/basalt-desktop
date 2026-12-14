// The paired machines, kept in one JSON file. Tokens are stored encrypted with the codec (the OS keychain in the app).
import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { MachineInfo } from "../shared/api";

export interface TokenCodec {
  encrypt(plain: string): Promise<Buffer>;
  decrypt(data: Buffer): Promise<string>;
}

export interface Machine extends MachineInfo {
  token: string;
}

type NewMachine = Omit<Machine, "id">;

interface Stored extends MachineInfo {
  token: string; // base64 of the encrypted token
}

interface FileShape {
  current: string | null;
  machines: Stored[];
}

export class MachineStore {
  private readonly file: string;

  constructor(dir: string, private readonly codec: TokenCodec) {
    mkdirSync(dir, { recursive: true });
    this.file = path.join(dir, "machines.json");
  }

  private read(): FileShape {
    let text: string;
    try {
      text = readFileSync(this.file, "utf8");
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code === "ENOENT") return { current: null, machines: [] };
      throw e;
    }
    try {
      return JSON.parse(text) as FileShape;
    } catch {
      throw new Error(`${this.file} is not valid JSON. Fix it or delete it and pair the machines again.`);
    }
  }

  private write(doc: FileShape): void {
    const tmp = `${this.file}.tmp`;
    writeFileSync(tmp, JSON.stringify(doc, null, 2), { mode: 0o600 });
    renameSync(tmp, this.file);
  }

  /** Add a machine; the first one added becomes the current one. */
  async add(m: NewMachine): Promise<MachineInfo> {
    const doc = this.read();
    const { token, ...info } = m;
    const stored: Stored = { id: randomUUID(), ...info, token: (await this.codec.encrypt(token)).toString("base64") };
    doc.machines.push(stored);
    doc.current ??= stored.id;
    this.write(doc);
    return strip(stored);
  }

  remove(id: string): void {
    const doc = this.read();
    doc.machines = doc.machines.filter((m) => m.id !== id);
    if (doc.current === id) doc.current = doc.machines[0]?.id ?? null;
    this.write(doc);
  }

  list(): MachineInfo[] {
    return this.read().machines.map(strip);
  }

  /** One machine with its token decrypted; throws when the id is unknown. */
  async get(id: string): Promise<Machine> {
    const s = this.read().machines.find((m) => m.id === id);
    if (!s) throw new Error(`No paired machine with id ${id}. Pair it again from the machines list.`);
    return { ...strip(s), token: await this.codec.decrypt(Buffer.from(s.token, "base64")) };
  }

  select(id: string): void {
    const doc = this.read();
    if (!doc.machines.some((m) => m.id === id)) throw new Error(`No paired machine with id ${id}.`);
    doc.current = id;
    this.write(doc);
  }

  current(): MachineInfo | null {
    const doc = this.read();
    const s = doc.machines.find((m) => m.id === doc.current);
    return s ? strip(s) : null;
  }
}

function strip({ token: _token, ...info }: Stored): MachineInfo {
  return info;
}
