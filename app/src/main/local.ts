// Local mode: find or download the Manager binary, keep a Manager running on this machine and pair with it.
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { promisify } from "node:util";
import releasePub from "../../resources/release.pub";
import { PinnedAgent, readText, send } from "./pinned";
import { download, fetchManifest, pickArtifact } from "./release";

export const RELEASE_URL = "https://github.com/jesdga95/basalt-desktop/releases/latest/download/release.json";
const DEFAULT_PORT = 7443;
const START_TIMEOUT_MS = 20000;

export interface PairResult {
  token: string;
  device: string;
  fingerprint: string;
  port: number;
  name: string;
}

export interface LocalOptions {
  /** The app's data folder: downloaded Managers live in `manager/<os>-<arch>/` below it. */
  userData: string;
  env?: NodeJS.ProcessEnv;
  onProgress?: (text: string) => void;
}

const execFileP = promisify(execFile);

/** The release manifest's name for this platform. */
export function platformName(): { os: string; arch: string } {
  const osName = { win32: "windows", darwin: "macos", linux: "linux" }[process.platform as string];
  if (!osName) throw new Error(`Local mode does not support ${process.platform}.`);
  return { os: osName, arch: process.arch };
}

/**
 * The Manager binary for a platform: BASALT_MANAGER_BIN (a build for this platform, for development and the smoke),
 * else the signed release's, downloaded once into the data folder.
 */
export async function managerBinary(env: NodeJS.ProcessEnv, userData: string, osName: string, arch: string, onProgress?: (text: string) => void): Promise<string> {
  if (env.BASALT_MANAGER_BIN) {
    const here = platformName();
    if (here.os !== osName || here.arch !== arch) throw new Error(`BASALT_MANAGER_BIN is a ${here.os}-${here.arch} build; this machine needs ${osName}-${arch}.`);
    return env.BASALT_MANAGER_BIN;
  }
  const file = path.join(userData, "manager", `${osName}-${arch}`, osName === "windows" ? "basalt-manager.exe" : "basalt-manager");
  if (existsSync(file)) return file;
  onProgress?.("Fetching the signed release list");
  const artifact = pickArtifact(await fetchManifest(RELEASE_URL, releasePub), "manager", osName, arch);
  mkdirSync(path.dirname(file), { recursive: true });
  onProgress?.(`Downloading ${artifact.name}`);
  await download(artifact.url, file, artifact.sha256);
  return file;
}

export class LocalManager {
  private child: ChildProcess | null = null;
  private readonly env: NodeJS.ProcessEnv;
  private readonly extraArgs: string[];

  constructor(private readonly opts: LocalOptions) {
    this.env = opts.env ?? process.env;
    this.extraArgs = (this.env.BASALT_MANAGER_ARGS ?? "").split(/\s+/).filter(Boolean);
  }

  /** The port the local Manager answers on: `--port` from BASALT_MANAGER_ARGS, else the default. */
  get port(): number {
    const at = this.extraArgs.indexOf("--port");
    return at >= 0 ? Number(this.extraArgs[at + 1]) : DEFAULT_PORT;
  }

  /** The Manager binary for this machine. */
  async binary(): Promise<string> {
    const { os: osName, arch } = platformName();
    return managerBinary(this.env, this.opts.userData, osName, arch, this.opts.onProgress);
  }

  /** True when something answers hello on the local port. */
  async running(): Promise<boolean> {
    const agent = new PinnedAgent(null);
    try {
      const res = await send({ host: "127.0.0.1", port: this.port, fingerprint: null }, agent, { method: "GET", path: "/m/v1/hello" });
      await readText(res);
      return res.statusCode === 200;
    } catch {
      return false;
    } finally {
      agent.destroy();
    }
  }

  /** Start the Manager unless one already answers; resolves when hello works. */
  async ensureRunning(): Promise<void> {
    if (await this.running()) return;
    const bin = await this.binary();
    this.opts.onProgress?.("Starting the Manager");
    let stderr = "";
    let exited: number | null = null;
    const child = spawn(bin, ["serve", ...this.extraArgs], { detached: true, stdio: ["ignore", "ignore", "pipe"], windowsHide: true });
    child.stderr?.on("data", (d: Buffer) => { stderr = (stderr + d).slice(-2000); });
    child.once("exit", (code) => { exited = code ?? -1; if (this.child === child) this.child = null; });
    child.once("error", (e) => { stderr += String(e); exited = -1; });
    this.child = child;
    const deadline = Date.now() + START_TIMEOUT_MS;
    while (Date.now() < deadline) {
      if (exited !== null) throw new Error(`The Manager stopped right after starting (exit ${exited}). ${stderr.trim()}`.trim());
      if (await this.running()) return;
      await new Promise((r) => setTimeout(r, 200));
    }
    this.stop();
    throw new Error(`The Manager did not answer on port ${this.port} within ${START_TIMEOUT_MS / 1000} seconds. ${stderr.trim()}`.trim());
  }

  /** Pair this app with the local Manager through the owner secret in its data folder. */
  async pair(name: string = os.hostname()): Promise<PairResult> {
    const bin = await this.binary();
    let stdout: string;
    try {
      ({ stdout } = await execFileP(bin, ["pair", "--direct", "--name", name, ...this.extraArgs], { windowsHide: true }));
    } catch (e) {
      const err = e as Error & { stderr?: string };
      throw new Error(`basalt-manager pair failed: ${(err.stderr || err.message).trim()}`);
    }
    const line = stdout.trim().split(/\r?\n/).at(-1) ?? "";
    try {
      return JSON.parse(line) as PairResult;
    } catch {
      throw new Error(`basalt-manager pair printed something unexpected: ${line.slice(0, 200)}`);
    }
  }

  /** Stop the Manager, only when this app started it. */
  stop(): void {
    this.child?.kill();
    this.child = null;
  }
}

/** Whether this computer can run the engine: Linux or Windows, and nvidia-smi lists a GPU within 5 s. */
export function localGpu(): Promise<boolean> {
  if (process.platform !== "linux" && process.platform !== "win32") return Promise.resolve(false);
  return execFileP("nvidia-smi", ["-L"], { timeout: 5000, windowsHide: true }).then(({ stdout }) => /^GPU \d+:/m.test(stdout), () => false);
}
