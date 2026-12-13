// The narrow API the renderer gets: every call goes to the main process, which holds tokens and pinned connections.
import { contextBridge, ipcRenderer } from "electron";
import type { AgentEvent, BasaltApi, InstallProgress, StreamMessage, StreamStatus } from "../shared/api";
import { PUSH, type Invocations, type Reply } from "../shared/channels";

async function call<C extends keyof Invocations>(channel: C, ...args: Invocations[C][0]): Promise<Invocations[C][1]> {
  const r = (await ipcRenderer.invoke(channel, ...args)) as Reply<Invocations[C][1]>;
  if (!r.ok) throw new Error(r.error);
  return r.value;
}

const streamListeners = new Set<(m: StreamMessage) => void>();
const statusListeners = new Set<(s: StreamStatus) => void>();
const agentListeners = new Set<(e: AgentEvent) => void>();
const fullScreenListeners = new Set<(on: boolean) => void>();
const progressListeners = new Map<number, (p: InstallProgress) => void>();
let nextId = 1;
let subscribed = false;
let agentSubscribed = false;

ipcRenderer.on(PUSH.streamMessage, (_e, m: StreamMessage) => streamListeners.forEach((cb) => cb(m)));
ipcRenderer.on(PUSH.streamStatus, (_e, s: StreamStatus) => statusListeners.forEach((cb) => cb(s)));
ipcRenderer.on(PUSH.agentEvent, (_e, ev: AgentEvent) => agentListeners.forEach((cb) => cb(ev)));
ipcRenderer.on(PUSH.fullScreen, (_e, on: boolean) => fullScreenListeners.forEach((cb) => cb(on)));
ipcRenderer.on(PUSH.progress, (_e, p: InstallProgress & { progressId: number }) => progressListeners.get(p.progressId)?.(p));

const api: BasaltApi = {
  machines: {
    list: () => call("machines:list") as ReturnType<BasaltApi["machines"]["list"]>,
    remove: (id) => call("machines:remove", id),
    select: (id) => call("machines:select", id),
    peek: (id) => call("machines:peek", id) as ReturnType<BasaltApi["machines"]["peek"]>,
    current: () => call("machines:current") as ReturnType<BasaltApi["machines"]["current"]>,
    discover: () => call("machines:discover") as ReturnType<BasaltApi["machines"]["discover"]>,
  },
  pickFolder: () => call("dialog:folder") as ReturnType<BasaltApi["pickFolder"]>,
  preview: { put: (html) => call("preview:put", html) as Promise<string> },
  image: {
    copy: (url) => call("image:copy", url) as Promise<void>,
    save: (url, name) => call("image:save", url, name) as Promise<string | null>,
  },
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
    request: (method, path, body, requestId) => call("manager:request", method, path, body, requestId),
    abort: (requestId) => call("manager:abort", requestId),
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
  agent: {
    request: (method, path, body, withMachine) => call("agent:request", method, path, body, withMachine),
    onEvent(cb) {
      agentListeners.add(cb);
      if (!agentSubscribed) {
        agentSubscribed = true;
        void call("agent:subscribe");
      }
      return () => agentListeners.delete(cb);
    },
  },
  window: {
    platform: process.platform,
    control: (op) => call("window:control", op),
    isFullScreen: () => call("window:fullscreen"),
    onFullScreen(cb) {
      fullScreenListeners.add(cb);
      return () => fullScreenListeners.delete(cb);
    },
  },
};

contextBridge.exposeInMainWorld("basalt", api);
