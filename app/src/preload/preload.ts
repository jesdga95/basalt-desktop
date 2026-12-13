// The narrow API the renderer gets: every call goes to the main process, which holds tokens and pinned connections.
import { contextBridge, ipcRenderer } from "electron";
import type { BasaltApi, ChatEvent, InstallProgress, StreamMessage, StreamStatus } from "../shared/api";
import { PUSH, type Invocations, type Reply } from "../shared/channels";

async function call<C extends keyof Invocations>(channel: C, ...args: Invocations[C][0]): Promise<Invocations[C][1]> {
  const r = (await ipcRenderer.invoke(channel, ...args)) as Reply<Invocations[C][1]>;
  if (!r.ok) throw new Error(r.error);
  return r.value;
}

const streamListeners = new Set<(m: StreamMessage) => void>();
const statusListeners = new Set<(s: StreamStatus) => void>();
const chatListeners = new Map<number, (e: ChatEvent) => void>();
const progressListeners = new Map<number, (p: InstallProgress) => void>();
let nextId = 1;
let subscribed = false;

ipcRenderer.on(PUSH.streamMessage, (_e, m: StreamMessage) => streamListeners.forEach((cb) => cb(m)));
ipcRenderer.on(PUSH.streamStatus, (_e, s: StreamStatus) => statusListeners.forEach((cb) => cb(s)));
ipcRenderer.on(PUSH.chatEvent, (_e, ev: ChatEvent) => {
  chatListeners.get(ev.id)?.(ev);
  if (ev.type !== "chunk") chatListeners.delete(ev.id);
});
ipcRenderer.on(PUSH.progress, (_e, p: InstallProgress & { progressId: number }) => progressListeners.get(p.progressId)?.(p));

const api: BasaltApi = {
  machines: {
    list: () => call("machines:list") as ReturnType<BasaltApi["machines"]["list"]>,
    remove: (id) => call("machines:remove", id),
    select: (id) => call("machines:select", id),
    current: () => call("machines:current") as ReturnType<BasaltApi["machines"]["current"]>,
    discover: () => call("machines:discover") as ReturnType<BasaltApi["machines"]["discover"]>,
  },
  chats: {
    list: () => call("chats:list") as ReturnType<BasaltApi["chats"]["list"]>,
    get: (id) => call("chats:get", id) as ReturnType<BasaltApi["chats"]["get"]>,
    put: (c) => call("chats:put", c) as ReturnType<BasaltApi["chats"]["put"]>,
    remove: (id) => call("chats:remove", id),
    search: (q) => call("chats:search", q) as ReturnType<BasaltApi["chats"]["search"]>,
  },
  pickFolder: () => call("dialog:folder") as ReturnType<BasaltApi["pickFolder"]>,
  pair: {
    local: () => call("pair:local") as ReturnType<BasaltApi["pair"]["local"]>,
    gpu: () => call("pair:gpu") as ReturnType<BasaltApi["pair"]["gpu"]>,
    lan: (host, port, code) => call("pair:lan", host, port, code) as ReturnType<BasaltApi["pair"]["lan"]>,
    async ssh(target, sshArgs, onProgress) {
      const id = nextId++;
      progressListeners.set(id, onProgress);
      try {
        return (await call("pair:ssh", target, sshArgs, id)) as Awaited<ReturnType<BasaltApi["pair"]["ssh"]>>;
      } finally {
        progressListeners.delete(id);
      }
    },
  },
  manager: {
    request: (method, path, body, machine) => call("manager:request", method, path, body, machine),
    onStream(cb, onStatus) {
      streamListeners.add(cb);
      if (onStatus) statusListeners.add(onStatus);
      if (!subscribed) {
        subscribed = true;
        void call("stream:subscribe");
      }
      return () => {
        streamListeners.delete(cb);
        if (onStatus) statusListeners.delete(onStatus);
      };
    },
  },
  chat: {
    async start(body, onEvent) {
      const id = nextId++;
      chatListeners.set(id, onEvent);
      try {
        await call("chat:start", id, body);
      } catch (e) {
        chatListeners.delete(id);
        throw e;
      }
      return id;
    },
    abort: (id) => call("chat:abort", id),
  },
  window: {
    platform: process.platform,
    control: (op) => call("window:control", op),
  },
};

contextBridge.exposeInMainWorld("basalt", api);
