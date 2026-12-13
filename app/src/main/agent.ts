// The agent process: the Rust binary that runs the loop, the tools and the chats. This module starts the bundled
// copy, reads where it listens and its token, and passes JSON requests and its event stream through. No agent logic.
import { spawn, type ChildProcess } from "node:child_process";
import { readFileSync } from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { binaryPath, platformName } from "./binaries";

const START_TIMEOUT_MS = 20000;

export interface AgentOptions {
  /** The app's data folder: the agent keeps its folders and docs in `agent/`, and chats in `chats/` as before. */
  userData: string;
  /** The app's resources folder, where the installer put the binaries. */
  resources: string;
  env?: NodeJS.ProcessEnv;
  hostname?: string;
}

interface Running { port: number; token: string }

export class AgentProcess {
  private child: ChildProcess | null = null;
  private starting: Promise<Running> | null = null;
  private readonly env: NodeJS.ProcessEnv;
  private readonly watchers = new Set<(ev: unknown) => void>();
  private events: http.ClientRequest | null = null;
  private timer: NodeJS.Timeout | null = null;

  constructor(private readonly opts: AgentOptions) {
    this.env = opts.env ?? process.env;
  }

  /** Start the agent unless it runs; resolves with its port and token once it printed its one line. */
  ensure(): Promise<Running> {
    this.starting ??= this.start().catch((e) => { this.starting = null; throw e; });
    return this.starting;
  }

  private start(): Promise<Running> {
    const { os: osName, arch } = platformName();
    const bin = binaryPath("agent", this.env, this.opts.resources, osName, arch);
    const args = ["--data-dir", path.join(this.opts.userData, "agent"), "--chats-dir", path.join(this.opts.userData, "chats"),
      "--name", this.opts.hostname ?? os.hostname(), "--stop-with-stdin"];
    const child = spawn(bin, args, { stdio: ["pipe", "pipe", "pipe"], windowsHide: true });
    this.child = child;
    return new Promise<Running>((resolve, reject) => {
      let out = "", err = "";
      const fail = (m: string): void => { clearTimeout(t); reject(new Error(`${m} ${err.trim()}`.trim())); };
      const t = setTimeout(() => { this.stop(); fail(`The agent did not start within ${START_TIMEOUT_MS / 1000} seconds.`); }, START_TIMEOUT_MS);
      child.stderr?.on("data", (d: Buffer) => { err = (err + d).slice(-2000); });
      child.stdout?.on("data", (d: Buffer) => {
        out += d;
        const line = out.split("\n").find((l) => l.startsWith("{"));
        if (!line) return;
        try {
          const j = JSON.parse(line) as { agent_port: number; token_file: string };
          clearTimeout(t);
          resolve({ port: j.agent_port, token: readFileSync(j.token_file, "utf8").trim() });
        } catch (e) {
          fail(`The agent printed something unexpected: ${(e as Error).message}`);
        }
      });
      child.once("error", (e) => fail(String(e)));
      child.once("exit", (code) => {
        if (this.child === child) { this.child = null; this.starting = null; }
        fail(`The agent stopped (exit ${code}).`);
      });
    });
  }

  /** One JSON request to the agent; throws the agent's `error` text on a non-2xx answer. */
  async request(method: string, path_: string, body?: unknown): Promise<unknown> {
    const { port, token } = await this.ensure();
    const data = body === undefined ? undefined : JSON.stringify(body);
    return new Promise((resolve, reject) => {
      const req = http.request({ host: "127.0.0.1", port, path: path_, method, headers: { authorization: `Bearer ${token}`, ...(data ? { "content-type": "application/json", "content-length": Buffer.byteLength(data) } : {}) } }, (res) => {
        let text = "";
        res.setEncoding("utf8");
        res.on("data", (c: string) => { text += c; });
        res.on("end", () => {
          const status = res.statusCode ?? 0;
          if (status < 200 || status >= 300) {
            let m = `HTTP ${status}`;
            try { m = (JSON.parse(text) as { error?: string }).error ?? m; } catch { /* not JSON */ }
            reject(new Error(m));
          } else resolve(text ? JSON.parse(text) : null);
        });
      });
      req.on("error", reject);
      if (data) req.write(data);
      req.end();
    });
  }

  /** Subscribe to the agent's events; the stream reconnects while anyone listens. Returns the unsubscribe. */
  subscribe(cb: (ev: unknown) => void): () => void {
    this.watchers.add(cb);
    if (!this.events && !this.timer) void this.connect();
    return () => {
      this.watchers.delete(cb);
      if (!this.watchers.size) { this.events?.destroy(); this.events = null; }
    };
  }

  private async connect(): Promise<void> {
    this.timer = null;
    if (!this.watchers.size) return;
    let run: Running;
    try { run = await this.ensure(); } catch { this.timer = setTimeout(() => void this.connect(), 2000); return; }
    const req = http.get({ host: "127.0.0.1", port: run.port, path: "/a/v1/events", headers: { authorization: `Bearer ${run.token}`, accept: "text/event-stream" } }, (res) => {
      res.setEncoding("utf8");
      let buf = "";
      res.on("data", (c: string) => {
        buf += c;
        let at: number;
        while ((at = buf.indexOf("\n\n")) >= 0) {
          const frame = buf.slice(0, at);
          buf = buf.slice(at + 2);
          const data = frame.split("\n").filter((l) => l.startsWith("data:")).map((l) => l.slice(5).replace(/^ /, "")).join("\n");
          if (data) this.watchers.forEach((w) => w(JSON.parse(data)));
        }
      });
      res.on("close", () => { if (this.events === req) this.events = null; this.reconnect(); });
    });
    req.on("error", () => { if (this.events === req) this.events = null; this.reconnect(); });
    this.events = req;
  }

  private reconnect(): void {
    if (this.watchers.size && !this.timer) this.timer = setTimeout(() => void this.connect(), 500);
  }

  stop(): void {
    this.events?.destroy();
    this.events = null;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.child?.stdin?.end();
    this.child?.kill();
    this.child = null;
    this.starting = null;
  }
}
