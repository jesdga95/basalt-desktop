// What the views draw from: the current machine, its Manager's answers and the live stream. One store, one listener list.
import type { BasaltApi, MachineInfo, StreamMessage } from "../shared/api";

/** The console's state object, one frame of the engine's /api/state/stream; every field may be missing. */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type StateFrame = Record<string, any>;

export interface ServerStatus {
  state: "stopped" | "starting" | "running" | "failed";
  port?: number;
  pid?: number | null;
  error?: string | null;
  /** The engine's /health answer while it runs; `images` says whether the model reads images. */
  health?: { images?: boolean } | null;
}

export interface LogLine {
  id: number;
  source?: string;
  text: string;
}

export interface Transfer {
  id: string;
  file?: string;
  kind?: string;
  step?: string;
  done: number;
  total: number;
  rate?: number;
  state: string;
  error?: string | null;
}

/** One piece the setup fetches, with bytes done and total. */
export interface SetupLane { id: string; label: string; detail: string; done: number; total: number; state: string; step?: string; damaged?: boolean }
/** The Manager's one-click setup: idle, running, done or failed, at a step (fetch, config, start, load, ready). */
export interface SetupState { state: string; step?: string; model?: string; alias?: string; error?: string | null; lanes: SetupLane[]; engine_only?: boolean; already?: boolean }

/** The box's hardware from the Manager's sampler (manager/src/sample.rs), engine running or not. */
export interface GpuNow { index: number; name: string; vram_mib: number; used_mib: number; util: number | null; power_w: number | null; temp_c: number | null; engine_mib: number | null }
export interface Hardware {
  gpus: GpuNow[]; cpu: string; cores: number; cpu_load: number; ram_total_mib: number; ram_used_mib: number;
  engine_ram_mib: number | null; disk: { path: string; total_mib: number; free_mib: number } | null; problems: string[];
}

export interface Store {
  machines: MachineInfo[];
  machine: MachineInfo | null;
  connected: boolean;
  streamError: string;
  server: ServerStatus;
  frame: StateFrame | null;
  logs: LogLine[];
  downloads: Map<string, Transfer>;
  jobs: Map<string, Transfer>;
  configVersion: number;
  setup: SetupState | null;
  hardware: Hardware | null;
  /** Whether the server's config names a model: without one there is nothing for the engine to serve, so it starts when a model is added. Null until read. */
  hasModel: boolean | null;
}

export const S: Store = {
  machines: [], machine: null, connected: false, streamError: "",
  server: { state: "stopped" }, frame: null, logs: [], downloads: new Map(), jobs: new Map(), configVersion: 0, setup: null, hardware: null, hasModel: null,
};

/** Whether a config text names a model. */
export const namesModel = (text: string): boolean => /"model"\s*:/.test(text);

/** Read whether the config names a model, and tell the views when it is known. */
export async function refreshHasModel(): Promise<void> {
  const c = await req<{ text: string }>("GET", "/m/v1/config").catch(() => null);
  if (!c) return;
  S.hasModel = namesModel(c.text);
  emit("configured");
}

const LOG_MAX = 2000;
const listeners = new Set<(why: string) => void>();
export const onChange = (cb: (why: string) => void): (() => void) => { listeners.add(cb); return () => listeners.delete(cb); };
export const emit = (why: string): void => listeners.forEach((cb) => cb(why));

// read from globalThis so modules that import the store also load in tests, where no preload runs
export const api: BasaltApi = (globalThis as unknown as { basalt: BasaltApi }).basalt;
let nextReq = 1;
/** A Manager route. Aborting `signal` closes the request all the way to the engine (a signal cannot cross the bridge, so the
 * page numbers the request and asks the main process to abort that number). */
export function req<T = unknown>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  if (!signal) return api.manager.request(method, path, body) as Promise<T>;
  signal.throwIfAborted();
  const id = nextReq++, abort = () => void api.manager.abort(id).catch(() => undefined);
  signal.addEventListener("abort", abort, { once: true });
  return (api.manager.request(method, path, body, id) as Promise<T>).finally(() => signal.removeEventListener("abort", abort));
}

export function handle(m: StreamMessage): void {
  switch (m.type) {
    case "state": {
      // every frame is the whole state object
      S.frame = m.data as StateFrame;
      emit("state");
      break;
    }
    case "hardware": {
      S.hardware = m.data as Hardware;
      emit("hardware");
      break;
    }
    case "log": {
      const lines = (m.lines as LogLine[]) || [];
      S.logs.push(...lines);
      if (S.logs.length > LOG_MAX) S.logs.splice(0, S.logs.length - LOG_MAX);
      emit("log");
      break;
    }
    case "server": {
      S.server = { ...S.server, state: m.state as ServerStatus["state"], error: (m.error as string) ?? null };
      if (S.server.state !== "running") S.frame = null;
      emit("server");
      break;
    }
    case "download": {
      S.downloads.set(m.id as string, m as unknown as Transfer);
      emit("download");
      break;
    }
    case "job": {
      S.jobs.set(m.id as string, m as unknown as Transfer);
      emit("job");
      break;
    }
    case "setup": {
      S.setup = m as unknown as SetupState;
      emit("setup");
      break;
    }
    case "config": {
      S.configVersion++;
      emit("config");
      void refreshHasModel();
      break;
    }
  }
}

/** Reset what belongs to one machine, after switching to another. */
export function resetMachine(): void {
  S.frame = null; S.logs = []; S.downloads.clear(); S.jobs.clear(); S.setup = null; S.hardware = null; S.hasModel = null;
  S.server = { state: "stopped" }; S.connected = false; S.streamError = "";
}

/** While the engine starts or a model loads: what is coming, and how far along it is (null otherwise). */
export function modelComing(): { name: string; percent: number | null } | null {
  if (loadedModel()) return null;
  const f = S.frame;
  const starting = S.server.state === "starting" || (S.server.state === "running" && !f);
  const live = f?.live || {};
  if (!starting && !(S.server.state === "running" && (live.state === "loading" || live.state === "starting" || live.load))) return null;
  const pct = live.load?.percent;
  return { name: String(f?.engine?.model || ""), percent: typeof pct === "number" ? pct : null };
}

/** The loaded model's id from the state frame, or "" while none is loaded. */
export function loadedModel(): string {
  const f = S.frame;
  if (!f || S.server.state !== "running") return "";
  const models: StateFrame[] = Array.isArray(f.models) ? f.models : [];
  const ready = models.find((m) => m?.status?.value === "loaded");
  return (ready?.id as string) || (f.engine?.model && f.live?.state !== "starting" && f.live?.state !== "loading" ? String(f.engine.model) : "");
}
