// The Electron main process: one window, the IPC surface the renderer uses, and the agent process and the connections to Managers.
import { app, BrowserWindow, safeStorage, shell } from "electron";
import path from "node:path";
import { AgentProcess } from "./agent";
import { registerIpc } from "./ipc";
import { guardFrames, registerPreviewScheme, servePreviews } from "./preview";
import type { TokenCodec } from "./machines";
import { Service } from "./service";
import { PUSH } from "../shared/channels";

function createWindow(): BrowserWindow {
  const win = new BrowserWindow({
    width: 1360,
    height: 860,
    minWidth: 960,
    minHeight: 640,
    backgroundColor: "#090b0d",
    title: "Basalt",
    // the top bar is the title bar: macOS keeps its traffic lights, centred on the 52px header row (12px lights at y 20); elsewhere the bar draws its own window buttons
    ...(process.platform === "darwin" ? { titleBarStyle: "hidden" as const, trafficLightPosition: { x: 18, y: 20 } } : { frame: false }),
    webPreferences: { preload: path.join(__dirname, "preload.js"), contextIsolation: true, sandbox: true, nodeIntegration: false },
  });
  win.removeMenu();
  // macOS full screen hides the traffic lights, so the renderer drops the room it keeps for them
  win.on("enter-full-screen", () => win.webContents.send(PUSH.fullScreen, true));
  win.on("leave-full-screen", () => win.webContents.send(PUSH.fullScreen, false));
  // links such as the NVIDIA driver page open in the browser, only over https
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (url.startsWith("https://")) void shell.openExternal(url);
    return { action: "deny" };
  });
  guardFrames(win.webContents);
  void win.loadFile(path.join(__dirname, "index.html"));
  return win;
}

const keychainCodec: TokenCodec = {
  encrypt(plain) {
    if (!safeStorage.isEncryptionAvailable()) {
      throw new Error("The OS keychain is not available, so the device token cannot be stored safely. On Linux, start a keyring (gnome-keyring or kwallet) and try again.");
    }
    return safeStorage.encryptString(plain);
  },
  decrypt: (data) => safeStorage.decryptString(data),
};

registerPreviewScheme();

void app.whenReady().then(() => {
  servePreviews();
  const userData = app.getPath("userData");
  // the installer's copy of the binaries: next to the app when packaged, in the project's resources in development
  const resources = app.isPackaged ? process.resourcesPath : path.join(__dirname, "..", "resources");
  const service = new Service({ userData, resources, codec: keychainCodec });
  const agent = new AgentProcess({ userData, resources });
  registerIpc(service, agent);
  app.on("will-quit", () => { agent.stop(); service.shutdown(); });
  createWindow();
  app.on("activate", () => { if (BrowserWindow.getAllWindows().length === 0) createWindow(); });
});
app.on("window-all-closed", () => { if (process.platform !== "darwin") app.quit(); });
