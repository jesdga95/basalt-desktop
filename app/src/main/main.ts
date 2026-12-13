// The Electron main process: one window, the IPC surface the renderer uses, and the agent process and the connections to Managers.
import { app, BrowserWindow, safeStorage, shell } from "electron";
import path from "node:path";
import { AgentProcess } from "./agent";
import { registerIpc } from "./ipc";
import { SaltyModel, SaltyRuntime, type PinnedFile } from "./salty";
import type { TokenCodec } from "./machines";
import { Service } from "./service";

function createWindow(): BrowserWindow {
  const win = new BrowserWindow({
    width: 1360,
    height: 860,
    minWidth: 960,
    minHeight: 640,
    backgroundColor: "#090b0d",
    title: "Basalt",
    // the top bar is the title bar: macOS keeps its traffic lights, elsewhere the bar draws its own window buttons
    ...(process.platform === "darwin" ? { titleBarStyle: "hiddenInset" as const } : { frame: false }),
    webPreferences: { preload: path.join(__dirname, "preload.js"), contextIsolation: true, sandbox: true, nodeIntegration: false },
  });
  win.removeMenu();
  // links such as the NVIDIA driver page open in the browser, only over https
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (url.startsWith("https://")) void shell.openExternal(url);
    return { action: "deny" };
  });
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

void app.whenReady().then(() => {
  const userData = app.getPath("userData");
  // the installer's copy of the binaries: next to the app when packaged, in the project's resources in development
  const resources = app.isPackaged ? process.resourcesPath : path.join(__dirname, "..", "resources");
  const service = new Service({ userData, resources, codec: keychainCodec });
  const agent = new AgentProcess({ userData, resources });
  // the end-to-end runs serve a small stand-in listing on loopback: BASALT_E2E_SALTY is {"source", "files"}
  const e2e = process.env.BASALT_E2E_SALTY ? (JSON.parse(process.env.BASALT_E2E_SALTY) as { source: string; files: PinnedFile[] }) : null;
  const salty = e2e ? new SaltyModel(userData, e2e.source, e2e.files) : new SaltyModel(userData);
  const runtime = new SaltyRuntime(salty, resources);
  registerIpc(service, agent, salty, runtime);
  app.on("will-quit", () => { agent.stop(); service.shutdown(); salty.stop(); runtime.stop(); });
  createWindow();
  app.on("activate", () => { if (BrowserWindow.getAllWindows().length === 0) createWindow(); });
});
app.on("window-all-closed", () => { if (process.platform !== "darwin") app.quit(); });
