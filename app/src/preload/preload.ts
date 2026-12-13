// The narrow API the renderer gets: every call goes to the main process, which holds tokens and pinned connections.
import { contextBridge } from "electron";

contextBridge.exposeInMainWorld("basalt", { version: "0.1.0" });
