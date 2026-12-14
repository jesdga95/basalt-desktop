// What the renderer can do, without Electron: paired machines, one connection per machine (through an SSH tunnel when
// needed) and the shared event stream.
import os from "node:os";
import type { InstallProgress, MachineInfo, MachinePeek, ModelEndpoint, StreamMessage, StreamStatus } from "../shared/api";
import { ManagerClient, type StreamHandle } from "./client";
import { managerPath } from "./binaries";
import { LocalManager } from "./local";
import { MachineStore, type Machine, type TokenCodec } from "./machines";
import { pairLan } from "./pair";
import { installOverSsh, openTunnel, type Tunnel } from "./ssh";

export interface ServiceOptions {
  userData: string;
  /** The app's resources folder: the bundled Manager builds are in `bin/`. */
  resources: string;
  codec: TokenCodec;
  env?: NodeJS.ProcessEnv;
  hostname?: string;
}

interface Connection {
  client: ManagerClient;
  tunnel?: Tunnel;
}

const PEEK_MS = 4000;

/** `user@host` or a bare ssh alias to the host part. */
const hostOf = (target: string): string => target.slice(target.lastIndexOf("@") + 1);

export class Service {
  readonly store: MachineStore;
  private readonly local: LocalManager;
  private readonly hostname: string;
  private readonly connections = new Map<string, Connection>();
  /** Connections being opened, so concurrent callers share one tunnel. */
  private readonly opening = new Map<string, Promise<Connection>>();
  private readonly subscribers = new Set<{ onMessage: (m: StreamMessage) => void; onStatus: (s: StreamStatus) => void }>();
  private upstream: { id: string; handle: StreamHandle } | null = null;

  constructor(private readonly opts: ServiceOptions) {
    this.store = new MachineStore(opts.userData, opts.codec);
    this.local = new LocalManager({ resources: opts.resources, env: opts.env });
    this.hostname = opts.hostname ?? os.hostname();
  }

  // Machines

  machines(): MachineInfo[] {
    return this.store.list();
  }

  currentMachine(): MachineInfo | null {
    return this.store.current();
  }

  removeMachine(id: string): void {
    this.drop(id);
    this.store.remove(id);
    this.restartStream();
  }

  /** What another paired machine is doing, for the server menu: its engine state and loaded model. A machine that
   * does not answer within a few seconds is offline. */
  async peek(id: string): Promise<MachinePeek> {
    const ask = async (): Promise<MachinePeek> => {
      const { client } = await this.connection(id);
      const st = (await client.request("GET", "/m/v1/server")) as { state: MachinePeek["state"] };
      if (st.state !== "running") return { state: st.state, model: "" };
      const f = (await client.request("GET", "/m/v1/state").catch(() => null)) as { models?: { id: string; status?: { value?: string } }[]; engine?: { model?: string } } | null;
      return { state: st.state, model: f?.models?.find((m) => m.status?.value === "loaded")?.id ?? f?.engine?.model ?? "" };
    };
    const offline = new Promise<MachinePeek>((r) => setTimeout(() => r({ state: "offline", model: "" }), PEEK_MS));
    return Promise.race([ask().catch((): MachinePeek => ({ state: "offline", model: "" })), offline]);
  }

  selectMachine(id: string): void {
    this.store.select(id);
    this.restartStream();
  }

  // Pairing

  async pairLocal(): Promise<MachineInfo> {
    await this.local.ensureRunning();
    const r = await this.local.pair(this.hostname);
    return await this.adopt({ name: r.name, kind: "local", host: "127.0.0.1", port: r.port, fingerprint: r.fingerprint, token: r.token });
  }

  async pairLan(host: string, port: number, code: string): Promise<MachineInfo> {
    const r = await pairLan(host, port, code, this.hostname);
    const hello = await new ManagerClient({ host, port, fingerprint: r.fingerprint, token: r.token }).hello();
    return await this.adopt({ name: hello.name, kind: "lan", host, port, fingerprint: r.fingerprint, token: r.token });
  }

  async pairSsh(target: string, sshArgs: string[], onProgress: (p: InstallProgress) => void): Promise<MachineInfo> {
    const r = await installOverSsh({
      target,
      args: sshArgs,
      name: this.hostname,
      binary: async (s) => managerPath(this.opts.env ?? process.env, this.opts.resources, s.os, s.arch),
      onProgress,
    });
    return await this.adopt({ name: r.name, kind: "ssh", host: hostOf(target), port: r.port, fingerprint: r.fingerprint, token: r.token, sshTarget: target, sshArgs });
  }

  private async adopt(m: Omit<Machine, "id">): Promise<MachineInfo> {
    const info = await this.store.add(m);
    this.store.select(info.id);
    this.restartStream();
    return info;
  }

  // Requests and chat

  /** A Manager route on the current machine. */
  async request(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<unknown> {
    return (await this.connection()).client.request(method, path, body, true, signal);
  }

  /** Where the agent reaches the current machine's Manager and engine: the host and port the app itself uses (an SSH
   * tunnel's local port included), the certificate fingerprint to pin, and the device token. Null with no machine. */
  async endpoint(): Promise<ModelEndpoint | null> {
    const m = this.store.current();
    if (!m) return null;
    const { client } = await this.connection(m.id);
    return client.endpoint();
  }

  // The event stream, shared by every subscriber

  subscribe(onMessage: (m: StreamMessage) => void, onStatus: (s: StreamStatus) => void): () => void {
    const sub = { onMessage, onStatus };
    this.subscribers.add(sub);
    this.restartStream();
    return () => {
      this.subscribers.delete(sub);
      this.restartStream();
    };
  }

  private restartStream(): void {
    this.upstream?.handle.close();
    this.upstream = null;
    const current = this.store.current();
    if (!current || this.subscribers.size === 0) return;
    const status = (s: StreamStatus): void => this.subscribers.forEach((x) => x.onStatus(s));
    const id = current.id;
    let closed = false;
    const handle: StreamHandle = { close: () => { closed = true; inner?.close(); } };
    let inner: StreamHandle | null = null;
    const open = async (): Promise<void> => {
      let conn: Connection;
      try {
        conn = await this.connection(id);
      } catch (e) {
        status({ state: "reconnecting", error: (e as Error).message });
        if (!closed) setTimeout(() => void open(), 3000);
        return;
      }
      if (closed) return;
      inner = conn.client.stream((m) => this.subscribers.forEach((x) => x.onMessage(m)), {
        onStatus: (s) => {
          status(s);
          // A dead tunnel cannot come back by itself: build a new connection.
          if (s.state === "reconnecting" && conn.tunnel && !conn.tunnel.isOpen() && !closed) {
            inner?.close();
            this.drop(id);
            setTimeout(() => void open(), 1000);
          }
        },
      });
    };
    this.upstream = { id, handle };
    void open();
  }

  // Connections

  private async connection(id?: string): Promise<Connection> {
    const machineId = id ?? this.store.current()?.id;
    if (!machineId) throw new Error("No machine is selected. Pair a machine first.");
    const existing = this.connections.get(machineId);
    if (existing && (!existing.tunnel || existing.tunnel.isOpen())) return existing;
    let open = this.opening.get(machineId);
    if (!open) {
      open = this.open(machineId).finally(() => this.opening.delete(machineId));
      this.opening.set(machineId, open);
    }
    return open;
  }

  private async open(machineId: string): Promise<Connection> {
    this.drop(machineId);
    const m = await this.store.get(machineId);
    let host = m.host;
    let port = m.port;
    let tunnel: Tunnel | undefined;
    if (m.kind === "local") {
      await this.local.ensureRunning();
    } else if (m.kind === "ssh" && !m.lan) {
      tunnel = await openTunnel({ target: m.sshTarget ?? m.host, args: m.sshArgs ?? [] }, m.port);
      host = "127.0.0.1";
      port = tunnel.port;
    }
    const conn: Connection = { client: new ManagerClient({ host, port, fingerprint: m.fingerprint, token: m.token }), tunnel };
    this.connections.set(machineId, conn);
    return conn;
  }

  private drop(id: string): void {
    const c = this.connections.get(id);
    c?.client.close();
    c?.tunnel?.close();
    this.connections.delete(id);
  }

  /** Close everything this app opened; stops the local Manager only if this app started it. */
  shutdown(): void {
    this.upstream?.handle.close();
    this.upstream = null;
    [...this.connections.keys()].forEach((id) => this.drop(id));
    this.local.stop();
  }
}
