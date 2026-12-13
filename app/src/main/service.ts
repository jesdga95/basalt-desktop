// What the renderer can do, without Electron: paired machines, one connection per machine (through an SSH tunnel when
// needed), the shared event stream and chat streams.
import os from "node:os";
import type { ChatBody, ChatEvent, InstallProgress, MachineInfo, StreamMessage, StreamStatus } from "../shared/api";
import { ManagerClient, type StreamHandle } from "./client";
import { LocalManager, managerBinary } from "./local";
import { MachineStore, type Machine, type TokenCodec } from "./machines";
import { pairLan } from "./pair";
import { installOverSsh, openTunnel, type Tunnel } from "./ssh";

export interface ServiceOptions {
  userData: string;
  codec: TokenCodec;
  env?: NodeJS.ProcessEnv;
  hostname?: string;
}

interface Connection {
  client: ManagerClient;
  tunnel?: Tunnel;
}

/** `user@host` or a bare ssh alias to the host part. */
const hostOf = (target: string): string => target.slice(target.lastIndexOf("@") + 1);

export class Service {
  readonly store: MachineStore;
  private readonly local: LocalManager;
  private readonly hostname: string;
  private readonly connections = new Map<string, Connection>();
  /** Connections being opened, so concurrent callers share one tunnel. */
  private readonly opening = new Map<string, Promise<Connection>>();
  private readonly chats = new Map<number, AbortController>();
  private readonly subscribers = new Set<{ onMessage: (m: StreamMessage) => void; onStatus: (s: StreamStatus) => void }>();
  private upstream: { id: string; handle: StreamHandle } | null = null;

  constructor(private readonly opts: ServiceOptions) {
    this.store = new MachineStore(opts.userData, opts.codec);
    this.local = new LocalManager({ userData: opts.userData, env: opts.env });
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

  selectMachine(id: string): void {
    this.store.select(id);
    this.restartStream();
  }

  // Pairing

  async pairLocal(): Promise<MachineInfo> {
    await this.local.ensureRunning();
    const r = await this.local.pair(this.hostname);
    return this.adopt({ name: r.name, kind: "local", host: "127.0.0.1", port: r.port, fingerprint: r.fingerprint, token: r.token });
  }

  async pairLan(host: string, port: number, code: string): Promise<MachineInfo> {
    const r = await pairLan(host, port, code, this.hostname);
    const hello = await new ManagerClient({ host, port, fingerprint: r.fingerprint, token: r.token }).hello();
    return this.adopt({ name: hello.name, kind: "lan", host, port, fingerprint: r.fingerprint, token: r.token });
  }

  async pairSsh(target: string, sshArgs: string[], onProgress: (p: InstallProgress) => void): Promise<MachineInfo> {
    const r = await installOverSsh({
      target,
      args: sshArgs,
      name: this.hostname,
      binary: (s) => managerBinary(this.opts.env ?? process.env, this.opts.userData, s.os, s.arch, (text) => onProgress({ step: "Fetch the Manager", output: text })),
      onProgress,
    });
    return this.adopt({ name: r.name, kind: "ssh", host: hostOf(target), port: r.port, fingerprint: r.fingerprint, token: r.token, sshTarget: target, sshArgs });
  }

  private adopt(m: Omit<Machine, "id">): MachineInfo {
    const info = this.store.add(m);
    this.store.select(info.id);
    this.restartStream();
    return info;
  }

  // Requests and chat

  /** A Manager route on the current machine, or on `machine`. */
  async request(method: string, path: string, body?: unknown, machine?: string): Promise<unknown> {
    return (await this.connection(machine)).client.request(method, path, body);
  }

  /** Start a streamed chat under the caller's `id`; `onEvent` always gets a final `done` or `error`. */
  async chat(id: number, body: ChatBody, onEvent: (e: ChatEvent) => void): Promise<void> {
    const { client } = await this.connection();
    const ac = new AbortController();
    this.chats.set(id, ac);
    client
      .chat(body, (data) => onEvent({ id, type: "chunk", data }), ac.signal)
      .then(() => onEvent({ id, type: "done" }))
      .catch((e: Error) => (ac.signal.aborted ? onEvent({ id, type: "done" }) : onEvent({ id, type: "error", error: e.message })))
      .finally(() => this.chats.delete(id));
  }

  abortChat(id: number): void {
    this.chats.get(id)?.abort();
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
    const m = this.store.get(machineId);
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
    this.chats.forEach((c) => c.abort());
    [...this.connections.keys()].forEach((id) => this.drop(id));
    this.local.stop();
  }
}
