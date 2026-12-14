// The types the main process, the preload script and the renderer share.

export type MachineKind = "local" | "lan" | "ssh";

/** A paired machine as the renderer sees it (the token never leaves the main process). */
export interface MachineInfo {
  id: string;
  name: string;
  kind: MachineKind;
  host: string;
  port: number;
  fingerprint: string;
  sshTarget?: string;
  sshArgs?: string[];
  /** The Manager listens on the LAN, so an ssh machine is reached directly instead of through a tunnel. */
  lan?: boolean;
}

/** Another paired machine at a glance: its engine's state ("offline" when it does not answer) and the loaded model. */
export interface MachinePeek { state: "stopped" | "starting" | "running" | "failed" | "offline"; model: string }

/** One message of `GET /m/v1/stream`: see docs/protocol.md. */
export interface StreamMessage {
  type: "state" | "log" | "server" | "download" | "job" | "config" | "setup" | "hardware";
  [key: string]: unknown;
}

export interface StreamStatus {
  state: "open" | "reconnecting";
  error?: string;
}

export interface ToolCall {
  id: string;
  type: "function";
  function: { name: string; arguments: string };
}

/** One message in OpenAI chat format, tool calls and tool results included. */
export interface ChatMessage {
  role: "system" | "user" | "assistant" | "tool";
  content: string;
  tool_calls?: ToolCall[];
  tool_call_id?: string;
}

/** A part of a message as sent: text, or an image as a data URL. */
export type ContentPart = { type: "text"; text: string } | { type: "image_url"; image_url: { url: string } };

/** A message as sent to the engine: like ChatMessage, with a user message's images as content parts. */
export type SentMessage = Omit<ChatMessage, "content"> & { content: string | ContentPart[] };

/** One report of an install step: it starts (`done` false) and later ends with its output. The report that ends the
 * system detection also carries `plan`, the names of every step in order. */
export interface InstallProgress {
  step: string;
  output: string;
  done: boolean;
  plan?: string[];
}

/** A workspace folder on this computer: the agent's tools for a chat in it run there. */
export interface ChatFolder { id: string; name: string; path: string }

/** Where the agent reaches a machine's Manager and engine. The app resolves it (tunnels included); the token never reaches the page. */
export interface ModelEndpoint { host: string; port: number; fingerprint: string | null; token: string }

export interface ChatSummary { id: string; title: string; folder: ChatFolder | null; updated: number; /** The title was written by the model. */ named?: boolean }

/** A chat that matched a search, with the text around the first match ("" when only the title matched). */
export interface ChatHit extends ChatSummary { snippet: string }

/** A Manager found on the local network: where to pair, and the certificate it announced. */
export interface FoundManager { name: string; host: string; port: number; fingerprint: string; version: string; /** The cards the box announces, such as "RTX 5090"; empty from an older Manager. */ gpus: string[] }

/** What the agent pushes: a patch of a chat's turns (replace from `from`, cut to `len`), whether it streams, its title. */
export type AgentEvent =
  | { type: "turns"; chat: string; from: number; len: number; turns: unknown[] }
  | { type: "status"; chat: string; streaming: boolean; stopped: boolean }
  | { type: "title"; chat: string; title: string }
  | { type: "folders" };

export interface BasaltApi {
  machines: {
    list(): Promise<MachineInfo[]>;
    remove(id: string): Promise<void>;
    select(id: string): Promise<void>;
    /** Another paired machine's engine state and model, for the server menu. */
    peek(id: string): Promise<MachinePeek>;
    current(): Promise<MachineInfo | null>;
    /** Managers announcing themselves on the local network (mDNS), found in a short browse. */
    discover(): Promise<FoundManager[]>;
  };
  /** A folder picked in the system dialog, or null when cancelled. */
  /** A PNG data URL to the clipboard, or saved where the person picks (its path, null when cancelled). */
  /** Serve an HTML page for the Files panel's preview; the URL it is served at. */
  preview: { put(html: string): Promise<string> };
  image: { copy(url: string): Promise<void>; save(url: string, name: string): Promise<string | null> };
  pair: {
    local(): Promise<MachineInfo>;
    /** Whether this computer can run the engine itself: Linux or Windows with an NVIDIA GPU that nvidia-smi lists. */
    gpu(): Promise<boolean>;
    lan(host: string, port: number, code: string): Promise<MachineInfo>;
    ssh(target: string, sshArgs: string[], onProgress: (p: InstallProgress) => void): Promise<MachineInfo>;
  };
  manager: {
    /** A Manager route on the current machine. With a `requestId` (the page's own number), `abort(requestId)` closes the
     * connection, so the Manager closes its own to the engine and the engine stops the request; the promise then rejects. */
    request(method: string, path: string, body?: unknown, requestId?: number): Promise<unknown>;
    abort(requestId: number): Promise<void>;
    /** Subscribe to the current machine's stream; returns the unsubscribe function. */
    onStream(cb: (m: StreamMessage) => void, onStatus?: (s: StreamStatus) => void): () => void;
  };
  agent: {
    /** A route of the agent on this computer; with `withMachine`, the current machine's endpoint goes in the body as `endpoint`. */
    request(method: string, path: string, body?: unknown, withMachine?: boolean): Promise<unknown>;
    /** Subscribe to the agent's events (turn patches, status, titles); returns the unsubscribe function. */
    onEvent(cb: (ev: AgentEvent) => void): () => void;
  };
  window: {
    platform: string;
    control(op: WindowOp): Promise<void>;
    /** Whether the window is full screen now. */
    isFullScreen(): Promise<boolean>;
    /** Hear the window enter or leave full screen; returns the unsubscribe function. */
    onFullScreen(cb: (on: boolean) => void): () => void;
  };
}

export type WindowOp = "minimize" | "maximize" | "close";

declare global {
  interface Window {
    basalt: BasaltApi;
  }
}
