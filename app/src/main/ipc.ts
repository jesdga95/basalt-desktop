// Wires the Service to the renderer: every call answers with a Reply, pushes go to the window that asked.
import { writeFile } from "node:fs/promises";
import { BrowserWindow, clipboard, ClipboardItem, dialog, ipcMain, type IpcMainInvokeEvent, type WebContents } from "electron";
import type { InstallProgress } from "../shared/api";
import { PUSH, type Invocations, type Reply } from "../shared/channels";
import type { AgentProcess } from "./agent";
import { discover } from "./discover";
import { localGpu } from "./local";
import type { Service } from "./service";
import { putPreview } from "./preview";

function handle<C extends keyof Invocations>(channel: C, fn: (e: IpcMainInvokeEvent, ...args: Invocations[C][0]) => unknown): void {
  ipcMain.handle(channel, async (e, ...args): Promise<Reply<unknown>> => {
    try {
      return { ok: true, value: await fn(e, ...(args as Invocations[C][0])) };
    } catch (err) {
      return { ok: false, error: (err as Error).message };
    }
  });
}

export function registerIpc(service: Service, agent: AgentProcess): void {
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
  // a PNG made in the page (the benchmark card), as a data URL: to the clipboard, or to a file the person names
  handle("preview:put", (_e, html) => putPreview(String(html)));
  handle("image:copy", async (_e, url) => {
    const m = /^data:image\/png;base64,(.+)$/.exec(String(url));
    if (!m) throw new Error("not a PNG");
    await clipboard.write([new ClipboardItem({ "image/png": new Blob([Buffer.from(m[1], "base64")], { type: "image/png" }) })]);
  });
  handle("image:save", async (e, url, name) => {
    const m = /^data:image\/png;base64,(.+)$/.exec(String(url));
    if (!m) throw new Error("not a PNG");
    const win = BrowserWindow.fromWebContents(e.sender);
    const opts = { defaultPath: String(name || "basalt-card.png").replace(/[^\w.-]+/g, "-"), filters: [{ name: "PNG image", extensions: ["png"] }] };
    const r = await (win ? dialog.showSaveDialog(win, opts) : dialog.showSaveDialog(opts));
    if (r.canceled || !r.filePath) return null;
    await writeFile(r.filePath, Buffer.from(m[1], "base64"));
    return r.filePath;
  });
  handle("pair:local", () => service.pairLocal());
  handle("pair:gpu", () => localGpu());
  handle("pair:lan", (_e, host, port, code) => service.pairLan(host, port, code));
  handle("pair:ssh", (e, target, sshArgs, progressId) =>
    service.pairSsh(target, sshArgs, (p: InstallProgress) => push(e.sender, PUSH.progress, { progressId, ...p })),
  );
  // a request the page can abort: its controller is kept under the window and the id the page chose
  const inflight = new Map<string, AbortController>();
  handle("manager:request", async (e, method, path, body, requestId) => {
    if (requestId === undefined) return service.request(method, path, body);
    const key = `${e.sender.id}:${requestId}`, ctl = new AbortController();
    inflight.set(key, ctl);
    try {
      return await service.request(method, path, body, ctl.signal);
    } finally {
      inflight.delete(key);
    }
  });
  handle("manager:abort", (e, requestId) => inflight.get(`${e.sender.id}:${requestId}`)?.abort());
  handle("agent:request", async (_e, method, path, body, withMachine) => {
    // the model's machine goes with the question; its token stays in this process
    if (withMachine) body = { ...(body as object), endpoint: await service.endpoint() };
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
  handle("window:fullscreen", (e) => BrowserWindow.fromWebContents(e.sender)?.isFullScreen() ?? false);
  handle("window:control", (e, op) => {
    const win = BrowserWindow.fromWebContents(e.sender);
    if (!win) return;
    if (op === "minimize") win.minimize();
    else if (op === "maximize") { if (win.isMaximized()) win.unmaximize(); else win.maximize(); }
    else win.close();
  });
}
