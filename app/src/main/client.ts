// The Manager protocol client: JSON requests, the event stream with reconnect, and streamed chat completions.
import { WebSocket } from "ws";
import type { StreamMessage, StreamStatus } from "../shared/api";
import { openWebSocket, PinnedAgent, readText, send, type Target } from "./pinned";

export interface ManagerEndpoint {
  host: string;
  port: number;
  fingerprint: string;
  token: string;
}

export interface Hello {
  product: string;
  version: string;
  protocol: number;
  name: string;
  fingerprint: string;
  os: string;
  arch: string;
}

export interface StreamHandle {
  close(): void;
}

export interface StreamOptions {
  onStatus?: (s: StreamStatus) => void;
  /** Reconnect delay bounds in milliseconds; the delay doubles from the first to the second. */
  backoffMs?: [number, number];
}

/** The text of an error answer: the Manager's `{error}`, or OpenAI style `{error: {message}}` from the proxied engine. */
function errorText(status: number, text: string): string {
  try {
    const e = (JSON.parse(text) as { error?: string | { message?: string } }).error;
    if (typeof e === "string") return e;
    if (e?.message) return e.message;
  } catch {
    // not JSON: fall through to the raw text
  }
  return `HTTP ${status}${text ? `: ${text.slice(0, 300)}` : ""}`;
}

export class ManagerClient {
  private readonly agent: PinnedAgent;
  private readonly target: Target;

  constructor(private readonly ep: ManagerEndpoint) {
    this.target = { host: ep.host, port: ep.port, fingerprint: ep.fingerprint };
    this.agent = new PinnedAgent(ep.fingerprint);
  }

  close(): void {
    this.agent.destroy();
  }

  hello(): Promise<Hello> {
    return this.request("GET", "/m/v1/hello", undefined, false) as Promise<Hello>;
  }

  /** One JSON request. Throws an Error carrying the Manager's `error` text on a non-2xx answer. */
  async request(method: string, path: string, body?: unknown, auth = true): Promise<unknown> {
    const res = await send(this.target, this.agent, {
      method,
      path,
      headers: this.headers(auth, body !== undefined),
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await readText(res);
    const status = res.statusCode ?? 0;
    if (status < 200 || status >= 300) throw new Error(errorText(status, text));
    return text === "" ? null : JSON.parse(text);
  }

  /** Subscribe to the event stream; reconnects with backoff until closed. */
  stream(onMessage: (m: StreamMessage) => void, opts: StreamOptions = {}): StreamHandle {
    const [minDelay, maxDelay] = opts.backoffMs ?? [500, 15000];
    let closed = false;
    let delay = minDelay;
    let ws: WebSocket | null = null;
    let timer: NodeJS.Timeout | null = null;

    const connect = (): void => {
      let lastError: string | undefined;
      ws = openWebSocket(this.target, this.agent, "/m/v1/stream", this.headers(true, false));
      ws.on("open", () => {
        delay = minDelay;
        opts.onStatus?.({ state: "open" });
      });
      ws.on("message", (data) => {
        try {
          onMessage(JSON.parse(String(data)) as StreamMessage);
        } catch (e) {
          lastError = `unreadable stream message: ${(e as Error).message}`;
        }
      });
      ws.on("error", (e) => { lastError = e.message; });
      ws.on("close", () => {
        if (closed) return;
        opts.onStatus?.({ state: "reconnecting", ...(lastError ? { error: lastError } : {}) });
        timer = setTimeout(connect, delay);
        delay = Math.min(delay * 2, maxDelay);
      });
    };
    connect();
    return {
      close: () => {
        closed = true;
        if (timer) clearTimeout(timer);
        ws?.close();
      },
    };
  }

  /** Streamed chat completion through the Manager's proxy: each `data:` frame goes to `onEvent`, resolves after [DONE]. */
  async chat(body: Record<string, unknown>, onEvent: (data: unknown) => void, signal?: AbortSignal): Promise<void> {
    const res = await send(this.target, this.agent, {
      method: "POST",
      path: "/v1/chat/completions",
      headers: { ...this.headers(true, true), accept: "text/event-stream" },
      body: JSON.stringify({ ...body, stream: true }),
      signal,
    });
    const status = res.statusCode ?? 0;
    if (status < 200 || status >= 300) throw new Error(errorText(status, await readText(res)));
    res.setEncoding("utf8");
    let buf = "";
    for await (const piece of res as AsyncIterable<string>) {
      buf += piece;
      let at: number;
      while ((at = buf.search(/\r?\n\r?\n/)) >= 0) {
        const frame = buf.slice(0, at);
        buf = buf.slice(at).replace(/^\r?\n\r?\n/, "");
        if (this.frame(frame, onEvent)) return;
      }
    }
    if (buf.trim() && this.frame(buf, onEvent)) return;
    throw new Error("The reply was cut off: the engine stopped or the connection to it closed. Retry once the engine runs again.");
  }

  /** Handle one SSE frame; true when it was [DONE]. */
  private frame(frame: string, onEvent: (data: unknown) => void): boolean {
    const data = frame.split(/\r?\n/).filter((l) => l.startsWith("data:")).map((l) => l.slice(5).replace(/^ /, "")).join("\n");
    if (data === "") return false;
    if (data === "[DONE]") return true;
    onEvent(JSON.parse(data));
    return false;
  }

  private headers(auth: boolean, json: boolean): Record<string, string> {
    return {
      ...(auth ? { authorization: `Bearer ${this.ep.token}` } : {}),
      ...(json ? { "content-type": "application/json" } : {}),
    };
  }
}
