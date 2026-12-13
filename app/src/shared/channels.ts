// The IPC channel names and payloads between the preload script and the main process.
import type { ChatBody, WindowOp } from "./api";

/** Every invoke answers with this, so errors reach the renderer as plain messages. */
export type Reply<T> = { ok: true; value: T } | { ok: false; error: string };

export interface Invocations {
  "machines:list": [[], unknown];
  "machines:remove": [[id: string], void];
  "machines:select": [[id: string], void];
  "machines:current": [[], unknown];
  "machines:discover": [[], unknown];
  "chats:list": [[], unknown];
  "chats:get": [[id: string], unknown];
  "chats:put": [[chat: unknown], unknown];
  "chats:remove": [[id: string], void];
  "chats:search": [[q: string], unknown];
  "dialog:folder": [[], unknown];
  "pair:local": [[], unknown];
  "pair:gpu": [[], unknown];
  "pair:lan": [[host: string, port: number, code: string], unknown];
  "pair:ssh": [[target: string, sshArgs: string[], progressId: number], unknown];
  "manager:request": [[method: string, path: string, body?: unknown, machine?: string], unknown];
  "stream:subscribe": [[], void];
  "chat:start": [[id: number, body: ChatBody], void];
  "chat:abort": [[id: number], void];
  "window:control": [[op: WindowOp], void];
}

/** Messages the main process pushes to the renderer. */
export const PUSH = {
  streamMessage: "stream:message",
  streamStatus: "stream:status",
  chatEvent: "chat:event",
  progress: "pair:progress",
} as const;
