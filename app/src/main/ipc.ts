// Wires the Service to the renderer: every call answers with a Reply, pushes go to the window that asked.
import { BrowserWindow, dialog, ipcMain, type IpcMainInvokeEvent, type WebContents } from "electron";
import type { InstallProgress } from "../shared/api";
import { PUSH, type Invocations, type Reply } from "../shared/channels";
import type { ChatStore } from "./chats";
import { discover } from "./discover";
import { localGpu } from "./local";
import type { Service } from "./service";

function handle<C extends keyof Invocations>(channel: C, fn: (e: IpcMainInvokeEvent, ...args: Invocations[C][0]) => unknown): void {
  ipcMain.handle(channel, async (e, ...args): Promise<Reply<unknown>> => {
    try {
      return { ok: true, value: await fn(e, ...(args as Invocations[C][0])) };
    } catch (err) {
      return { ok: false, error: (err as Error).message };
    }
  });
}

export function registerIpc(service: Service, chats: ChatStore): void {
  const subscribed = new Set<number>();
  const push = (wc: WebContents, channel: string, payload: unknown): void => {
    if (!wc.isDestroyed()) wc.send(channel, payload);
  };

  handle("machines:list", () => service.machines());
  handle("machines:remove", (_e, id) => service.removeMachine(id));
  handle("machines:select", (_e, id) => service.selectMachine(id));
  handle("machines:current", () => service.currentMachine());
  handle("machines:discover", () => discover());
  handle("chats:list", () => chats.list());
  handle("chats:get", (_e, id) => chats.get(id));
  handle("chats:put", (_e, c) => chats.put(c as Parameters<ChatStore["put"]>[0]));
  handle("chats:remove", (_e, id) => chats.remove(id));
  handle("chats:search", (_e, q) => chats.search(q));
  handle("dialog:folder", async (e) => {
    const win = BrowserWindow.fromWebContents(e.sender);
    const r = await (win ? dialog.showOpenDialog(win, { properties: ["openDirectory"] }) : dialog.showOpenDialog({ properties: ["openDirectory"] }));
    return r.canceled ? null : (r.filePaths[0] ?? null);
  });
  handle("pair:local", () => service.pairLocal());
  handle("pair:gpu", () => localGpu());
  handle("pair:lan", (_e, host, port, code) => service.pairLan(host, port, code));
  handle("pair:ssh", (e, target, sshArgs, progressId) =>
    service.pairSsh(target, sshArgs, (p: InstallProgress) => push(e.sender, PUSH.progress, { progressId, ...p })),
  );
  handle("manager:request", (_e, method, path, body, machine) => service.request(method, path, body, machine));
  handle("stream:subscribe", (e) => {
    const wc = e.sender;
    if (subscribed.has(wc.id)) return;
    subscribed.add(wc.id);
    const unsubscribe = service.subscribe(
      (m) => push(wc, PUSH.streamMessage, m),
      (s) => push(wc, PUSH.streamStatus, s),
    );
    wc.once("destroyed", () => { subscribed.delete(wc.id); unsubscribe(); });
  });
  handle("chat:start", (e, id, body) => service.chat(id, body, (ev) => push(e.sender, PUSH.chatEvent, ev)));
  handle("chat:abort", (_e, id) => service.abortChat(id));
  handle("window:control", (e, op) => {
    const win = BrowserWindow.fromWebContents(e.sender);
    if (!win) return;
    if (op === "minimize") win.minimize();
    else if (op === "maximize") { if (win.isMaximized()) win.unmaximize(); else win.maximize(); }
    else win.close();
  });
}
