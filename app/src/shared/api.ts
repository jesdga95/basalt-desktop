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

/** One message of `GET /m/v1/stream`: see docs/protocol.md. */
export interface StreamMessage {
  type: "state" | "log" | "server" | "download" | "job" | "config";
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

/** The body of the proxied POST /v1/chat/completions; the main process always streams. */
export interface ChatBody {
  model?: string;
  messages: ChatMessage[];
  [key: string]: unknown;
}

export type ChatEvent =
  | { id: number; type: "chunk"; data: unknown }
  | { id: number; type: "done" }
  | { id: number; type: "error"; error: string };

export interface InstallProgress {
  step: string;
  output: string;
}

/** A workspace folder on a machine: tools for a chat in it run there. */
export interface ChatFolder { machine: string; id: string; name: string; path: string }

export interface ChatSummary { id: string; title: string; folder: ChatFolder | null; updated: number }

/** A saved conversation: the turns as the renderer keeps them (OpenAI messages plus display fields). */
export interface ChatRecord extends ChatSummary { turns: unknown[] }

/** A Manager found on the local network: where to pair, and the certificate it announced. */
export interface FoundManager { name: string; host: string; port: number; fingerprint: string; version: string }

export interface BasaltApi {
  machines: {
    list(): Promise<MachineInfo[]>;
    remove(id: string): Promise<void>;
    select(id: string): Promise<void>;
    current(): Promise<MachineInfo | null>;
    /** Managers announcing themselves on the local network (mDNS), found in a short browse. */
    discover(): Promise<FoundManager[]>;
  };
  chats: {
    list(): Promise<ChatSummary[]>;
    get(id: string): Promise<ChatRecord>;
    put(c: Omit<ChatRecord, "id" | "updated"> & { id?: string }): Promise<ChatRecord>;
    remove(id: string): Promise<void>;
  };
  /** A folder picked in the system dialog, or null when cancelled. */
  pickFolder(): Promise<string | null>;
  pair: {
    local(): Promise<MachineInfo>;
    lan(host: string, port: number, code: string): Promise<MachineInfo>;
    ssh(target: string, sshArgs: string[], onProgress: (p: InstallProgress) => void): Promise<MachineInfo>;
  };
  manager: {
    /** A Manager route on the current machine, or on `machine` (a workspace folder's). */
    request(method: string, path: string, body?: unknown, machine?: string): Promise<unknown>;
    /** Subscribe to the current machine's stream; returns the unsubscribe function. */
    onStream(cb: (m: StreamMessage) => void, onStatus?: (s: StreamStatus) => void): () => void;
  };
  chat: {
    start(body: ChatBody, onEvent: (e: ChatEvent) => void): Promise<number>;
    abort(id: number): Promise<void>;
  };
  window: {
    platform: string;
    control(op: WindowOp): Promise<void>;
  };
}

export type WindowOp = "minimize" | "maximize" | "close";

declare global {
  interface Window {
    basalt: BasaltApi;
  }
}
