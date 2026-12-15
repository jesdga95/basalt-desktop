// Electron provides the existing OS keychain and services. GPUI owns the only window.
import { app, safeStorage } from "electron";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import path from "node:path";
import { AgentProcess } from "../main/agent";
import { keychainCodec } from "../main/keychain";
import { Service } from "../main/service";
import { Session } from "./session";

const root = path.resolve(__dirname,"..");
const profile = process.env.BASALT_E2E_USER_DATA || path.join(app.getPath("appData"),"Basalt GPUI");
app.setPath("userData",profile);
app.dock?.hide();
void app.whenReady().then(() => {
  const opts = {userData:profile, resources:path.join(root,"resources")};
  const service = new Service({...opts,codec:keychainCodec(safeStorage)});
  const agent = new AgentProcess(opts);
  const binary = path.join(root,"native","target","debug",process.platform === "darwin" ? "Basalt.app/Contents/MacOS/Basalt" : process.platform === "win32" ? "basalt-desktop.exe" : "basalt-desktop");
  const child = spawn(binary,[],{env:{...process.env,BASALT_NATIVE_PROFILE:profile},stdio:["pipe","pipe","inherit"]});
  const session = new Session(service,agent,packet => {
    if (child.stdin.writable) child.stdin.write(JSON.stringify(packet)+"\n");
  });
  createInterface({input:child.stdout}).on("line",line => void session.receive(line));
  child.stdin.on("error",err => { if ((err as NodeJS.ErrnoException).code !== "EPIPE") console.error(err.message); });
  child.on("error",err => { console.error(err.message); app.quit(); });
  child.on("exit",(code,signal) => { if (signal || code) console.error("GPUI exited",signal || code); app.quit(); });
  app.on("will-quit",() => {
    session.close();
    child.stdin.end();
    agent.stop();
    service.shutdown();
  });
}).catch(err => { console.error(err.message); app.exit(1); });
