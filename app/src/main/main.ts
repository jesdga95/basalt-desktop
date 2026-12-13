// The Electron main process: one window, the IPC surface the renderer uses, and the connections to Managers.
import { app, BrowserWindow, safeStorage, shell } from "electron";
import path from "node:path";
import { ChatStore } from "./chats";
import { registerIpc } from "./ipc";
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
  const service = new Service({
    userData: app.getPath("userData"),
    codec: keychainCodec,
  });
  registerIpc(service, new ChatStore(app.getPath("userData")));
  app.on("will-quit", () => service.shutdown());
  createWindow();
  app.on("activate", () => { if (BrowserWindow.getAllWindows().length === 0) createWindow(); });
});
app.on("window-all-closed", () => { if (process.platform !== "darwin") app.quit(); });
