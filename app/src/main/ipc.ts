// Wires the Service to the renderer: every call answers with a Reply, pushes go to the window that asked.
import { BrowserWindow, dialog, ipcMain, type IpcMainInvokeEvent, type WebContents } from "electron";
import type { InstallProgress } from "../shared/api";
import { PUSH, type Invocations, type Reply } from "../shared/channels";
import type { AgentProcess } from "./agent";
import { discover } from "./discover";
import { localGpu } from "./local";
import type { SaltyModel, SaltyRuntime } from "./salty";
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

export function registerIpc(service: Service, agent: AgentProcess, salty: SaltyModel, runtime: SaltyRuntime): void {
  const subscribed = new Set<number>();
  const push = (wc: WebContents, channel: string, payload: unknown): void => {
    if (!wc.isDestroyed()) wc.send(channel, payload);
  };

  handle("machines:list", () => service.machines());
  handle("machines:remove", (_e, id) => service.removeMachine(id));
  handle("machines:select", (_e, id) => service.selectMachine(id));
  handle("machines:peek", (_e, id) => service.peek(id));
  handle("machines:current", () => service.currentMachine());
  handle("machines:discover", () => discover());
  handle("dialog:folder", async (e) => {
    const win = BrowserWindow.fromWebContents(e.sender);
    const r = await (win ? dialog.showOpenDialog(win, { properties: ["openDirectory"] }) : dialog.showOpenDialog({ properties: ["openDirectory"] }));
    return r.canceled ? null : (r.filePaths[0] ?? null);
  });
  handle("salty:status", () => salty.current());
  // once the files are in, the runtime starts right away, so Salty's first answer does not wait for it to load
  handle("salty:fetch", async () => { await salty.fetch(); if (salty.modelPath()) void runtime.ensure().catch(() => {}); });
  handle("pair:local", () => service.pairLocal());
  handle("pair:gpu", () => localGpu());
  handle("pair:lan", (_e, host, port, code) => service.pairLan(host, port, code));
  handle("pair:ssh", (e, target, sshArgs, progressId) =>
    service.pairSsh(target, sshArgs, (p: InstallProgress) => push(e.sender, PUSH.progress, { progressId, ...p })),
  );
  handle("manager:request", (_e, method, path, body) => service.request(method, path, body));
  handle("agent:request", async (_e, method, path, body, withMachine) => {
    // the model's machine goes with the question; its token stays in this process
    // Salty's questions go to his own runtime on this computer, and only there; he reads the machine when there is one
    const salty = (body as { agent?: string } | undefined)?.agent === "salty";
    if (withMachine) body = { ...(body as object), endpoint: await (salty ? service.endpoint().catch(() => null) : service.endpoint()) };
    if (salty) body = { ...(body as object), salty: await runtime.ensure() };
    return agent.request(method, path, body);
  });
  const agentSubs = new Set<number>();
  handle("agent:subscribe", (e) => {
    const wc = e.sender;
    if (agentSubs.has(wc.id)) return;
    agentSubs.add(wc.id);
    const off = agent.subscribe((ev) => push(wc, PUSH.agentEvent, ev));
    wc.once("destroyed", () => { agentSubs.delete(wc.id); off(); });
  });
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
  handle("window:control", (e, op) => {
    const win = BrowserWindow.fromWebContents(e.sender);
    if (!win) return;
    if (op === "minimize") win.minimize();
    else if (op === "maximize") { if (win.isMaximized()) win.unmaximize(); else win.maximize(); }
    else win.close();
  });
}
