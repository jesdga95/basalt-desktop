// The IPC channel names and payloads between the preload script and the main process.
import type { WindowOp } from "./api";

/** Every invoke answers with this, so errors reach the renderer as plain messages. */
export type Reply<T> = { ok: true; value: T } | { ok: false; error: string };

export interface Invocations {
  "machines:list": [[], unknown];
  "machines:remove": [[id: string], void];
  "machines:select": [[id: string], void];
  "machines:peek": [[id: string], unknown];
  "machines:current": [[], unknown];
  "machines:discover": [[], unknown];
  "dialog:folder": [[], unknown];
  "image:copy": [[url: string], unknown];
  "preview:put": [[html: string], unknown];
  "image:save": [[url: string, name: string], unknown];
  "pair:local": [[], unknown];
  "pair:gpu": [[], unknown];
  "pair:lan": [[host: string, port: number, code: string], unknown];
  "pair:ssh": [[target: string, sshArgs: string[], progressId: number], unknown];
  "manager:request": [[method: string, path: string, body?: unknown, requestId?: number], unknown];
  "manager:abort": [[requestId: number], void];
  "agent:request": [[method: string, path: string, body?: unknown, withMachine?: boolean], unknown];
  "agent:subscribe": [[], void];
  "stream:subscribe": [[], void];
  "window:control": [[op: WindowOp], void];
  "window:fullscreen": [[], boolean];
}

/** Messages the main process pushes to the renderer. */
export const PUSH = {
  fullScreen: "window:full-screen",
  streamMessage: "stream:message",
  streamStatus: "stream:status",
  agentEvent: "agent:event",
  progress: "pair:progress",
} as const;
