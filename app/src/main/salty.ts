// Salty's own model, too big to ship in the installer: fetched on the first launch, before the welcome, into the app's
// data folder ("Getting everything ready"). Each file is pinned here by size and SHA-256; a download resumes from its
// .part file after a restart, a dropped connection or Try again, and a file is used only once its checksum matches.
// On later launches the files are found checked and the screen never shows. `SaltyRuntime` then runs the bundled
// basalt-salty on them, on 127.0.0.1, for as long as the app runs: Salty's questions go to it and nowhere else.
import { spawn, type ChildProcess } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { createReadStream, createWriteStream, existsSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { SaltyStatus } from "../shared/api";
import { binaryPath, platformName } from "./binaries";

/** Where the pinned files are served. A placeholder until the real location is published. */
export const SALTY_SOURCE = "https://salty-model.invalid/basalt/salty/";

/** The files Salty needs, pinned: name, size in bytes and SHA-256. Placeholders until the real files are published. */
export const SALTY_FILES: readonly PinnedFile[] = [
  { file: "LFM3-1.7B-Salty-Q4_K_M.gguf", size: 0, sha256: "" },
  { file: "tokenizer.json", size: 0, sha256: "" },
];

export interface PinnedFile { file: string; size: number; sha256: string }

async function hashFile(file: string): Promise<string> {
  const h = createHash("sha256");
  for await (const chunk of createReadStream(file)) h.update(chunk as Buffer);
  return h.digest("hex");
}

/** Download `url` into `dest` and check it against its pin. A `dest.part` left by an earlier try is resumed with a Range
 * request (or started over when the server ignores it); a file that does not match its size or checksum is removed and
 * the call fails. `progress` hears bytes done and the total. */
export async function fetchPinned(url: string, dest: string, pin: PinnedFile, progress: (done: number, total: number) => void, signal?: AbortSignal): Promise<void> {
  if (!/^[0-9a-f]{64}$/.test(pin.sha256) || !pin.size) throw new Error(`${pin.file} has no pinned size and checksum yet`);
  const part = `${dest}.part`;
  let have = existsSync(part) ? statSync(part).size : 0;
  if (have > pin.size) { rmSync(part); have = 0; }
  const h = createHash("sha256");
  if (have) for await (const chunk of createReadStream(part)) h.update(chunk as Buffer);
  if (have < pin.size) {
    const res = await fetch(url, { headers: have ? { Range: `bytes=${have}-` } : {}, signal });
    if (!res.ok || !res.body) throw new Error(`${pin.file}: the server answered ${res.status}`);
    // a server that ignores the Range header sends the whole file: start over
    const resumed = have > 0 && res.status === 206;
    if (!resumed) have = 0;
    const hash = resumed ? h : createHash("sha256");
    const out = createWriteStream(part, { flags: have ? "a" : "w" });
    try {
      let done = have;
      for await (const chunk of res.body as unknown as AsyncIterable<Uint8Array>) {
        hash.update(chunk);
        done += chunk.length;
        if (done > pin.size) throw new Error(`${pin.file} is larger than its pinned size`);
        if (!out.write(chunk)) await new Promise((r) => out.once("drain", r));
        progress(done, pin.size);
      }
      await new Promise<void>((r, j) => out.end((e?: Error | null) => (e ? j(e) : r())));
      return finish(hash.digest("hex"), done);
    } catch (e) {
      out.destroy();
      throw e;
    }
  }
  return finish(h.digest("hex"), have);

  function finish(sum: string, size: number): void {
    if (size !== pin.size || sum !== pin.sha256) {
      rmSync(part, { force: true });
      throw new Error(`${pin.file} does not match its pinned checksum; it will be fetched again`);
    }
    renameSync(part, dest);
  }
}

/** Whether an error means there is no internet connection, rather than a server or checksum problem. */
export function offline(e: unknown): boolean {
  const err = e as { code?: string; cause?: { code?: string } };
  const code = err?.cause?.code ?? err?.code ?? "";
  return ["ENOTFOUND", "EAI_AGAIN", "ENETUNREACH", "ENETDOWN", "ECONNREFUSED", "EHOSTUNREACH", "ETIMEDOUT", "UND_ERR_CONNECT_TIMEOUT"].includes(code);
}

/** Salty's files on this computer: checks them, fetches what is missing on request, and says how far along it is. */
export class SaltyModel {
  private status: SaltyStatus = { state: "checking", done: 0, total: 0, error: "" };
  private running: Promise<void> | null = null;
  private abort = new AbortController();
  readonly dir: string;

  constructor(userData: string, private readonly source = SALTY_SOURCE, private readonly files: readonly PinnedFile[] = SALTY_FILES) {
    this.dir = path.join(userData, "salty");
  }

  current(): SaltyStatus { return { ...this.status }; }

  /** The model file, once every file is here and checked. */
  modelPath(): string | null {
    return this.status.state === "ready" ? path.join(this.dir, this.files[0].file) : null;
  }

  /** Check the files and fetch what is missing (again, after a failure: finished bytes are kept). One run at a time. */
  fetch(): Promise<void> {
    if (this.status.state === "ready") return Promise.resolve();
    this.running ??= this.run().finally(() => { this.running = null; });
    return this.running;
  }

  stop(): void { this.abort.abort(); }

  private async run(): Promise<void> {
    mkdirSync(this.dir, { recursive: true });
    const total = this.files.reduce((n, f) => n + f.size, 0);
    let before = 0;
    this.status = { state: "checking", done: 0, total, error: "" };
    try {
      for (const f of this.files) {
        const dest = path.join(this.dir, f.file);
        if (!(await this.checked(dest, f))) {
          const at = Date.now(), from = before + (existsSync(`${dest}.part`) ? statSync(`${dest}.part`).size : 0);
          await fetchPinned(new URL(f.file, this.source).toString(), dest, f, (d) => {
            const done = before + d, secs = (Date.now() - at) / 1000;
            this.status = { state: "fetching", done, total, error: "", rate: secs > 1 ? (done - from) / secs : 0 };
          }, this.abort.signal);
          writeFileSync(`${dest}.sha256`, f.sha256);
        }
        before += f.size;
      }
      this.status = { state: "ready", done: total, total, error: "" };
    } catch (e) {
      if (this.abort.signal.aborted) return;
      this.status = { state: offline(e) ? "offline" : "failed", done: this.status.done, total, error: (e as Error).message };
    }
  }

  /** Whether `dest` is already here and checked: its size matches and its checksum was recorded beside it (hashing a
   * gigabyte on every launch would be slow), else it is hashed once now. */
  private async checked(dest: string, f: PinnedFile): Promise<boolean> {
    if (!existsSync(dest) || !f.size || statSync(dest).size !== f.size) return false;
    if (existsSync(`${dest}.sha256`) && readFileSync(`${dest}.sha256`, "utf8").trim() === f.sha256) return true;
    if ((await hashFile(dest)) !== f.sha256) { rmSync(dest); return false; }
    writeFileSync(`${dest}.sha256`, f.sha256);
    return true;
  }
}

/** Where Salty's runtime listens and the token it wants. */
export interface SaltyEndpoint { host: string; port: number; fingerprint: null; token: string }

const RUNTIME_START_MS = 60_000;

/** basalt-salty, run on the checked model as a child of the app: a port the OS picks on 127.0.0.1, a fresh token in a
 * file only this user can read, and stdin held open so it stops with the app. Started once, on the first need. */
export class SaltyRuntime {
  private child: ChildProcess | null = null;
  private starting: Promise<SaltyEndpoint> | null = null;

  constructor(private readonly model: SaltyModel, private readonly resources: string, private readonly env: NodeJS.ProcessEnv = process.env) {}

  ensure(): Promise<SaltyEndpoint> {
    this.starting ??= this.start().catch((e) => { this.starting = null; throw e; });
    return this.starting;
  }

  stop(): void {
    this.child?.kill();
    this.child = null;
    this.starting = null;
  }

  private start(): Promise<SaltyEndpoint> {
    const modelFile = this.model.modelPath();
    if (!modelFile) return Promise.reject(new Error("Salty's model is not downloaded yet."));
    const { os: osName, arch } = platformName();
    const bin = binaryPath("salty", this.env, this.resources, osName, arch);
    const token = randomBytes(24).toString("hex");
    const tokenFile = path.join(this.model.dir, "token");
    rmSync(tokenFile, { force: true });
    writeFileSync(tokenFile, token, { mode: 0o600 });
    const child = spawn(bin, ["serve", "--model", modelFile, "--tokenizer", path.join(this.model.dir, "tokenizer.json"), "--token-file", tokenFile, "--stop-with-stdin"],
      { stdio: ["pipe", "pipe", "pipe"], windowsHide: true });
    this.child = child;
    return new Promise<SaltyEndpoint>((resolve, reject) => {
      let out = "", err = "";
      const fail = (m: string): void => { clearTimeout(t); reject(new Error(`${m} ${err.trim()}`.trim())); };
      const t = setTimeout(() => { this.stop(); fail(`Salty's runtime did not start within ${RUNTIME_START_MS / 1000} seconds.`); }, RUNTIME_START_MS);
      child.stderr?.on("data", (d: Buffer) => { err = (err + d).slice(-2000); });
      child.stdout?.on("data", (d: Buffer) => {
        out += d;
        const m = /^port=(\d+)$/m.exec(out);
        if (!m) return;
        clearTimeout(t);
        resolve({ host: "127.0.0.1", port: Number(m[1]), fingerprint: null, token });
      });
      child.once("error", (e) => fail(String(e)));
      child.once("exit", (code) => {
        if (this.child === child) { this.child = null; this.starting = null; }
        fail(`Salty's runtime stopped (exit ${code}).`);
      });
    });
  }
}
