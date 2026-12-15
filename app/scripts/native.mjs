import { build } from "esbuild";
import { execFileSync } from "node:child_process";
import electron from "electron";
import { copyFileSync, mkdirSync, renameSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../",import.meta.url));
const run = (cmd,args,env=process.env) => execFileSync(cmd,args,{cwd:root,stdio:"inherit",env});
const name = process.platform === "win32" ? "basalt-agent.exe" : "basalt-agent";
if (!process.env.BASALT_AGENT_BIN) run("cargo",["build","-p","basalt-agent","--locked"]);
run("cargo",["build","--locked","--manifest-path","native/Cargo.toml"]);
if (process.platform === "darwin") {
  const app = path.join(root,"native/target/debug/Basalt.app/Contents");
  const exe = path.join(app,"MacOS/Basalt");
  mkdirSync(path.dirname(exe),{recursive:true});
  copyFileSync(path.join(root,"native/target/debug/basalt-desktop"),exe+".new");
  renameSync(exe+".new",exe);
  writeFileSync(path.join(app,"Info.plist"),`<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.basaltllm.native-dev</string>
<key>CFBundleName</key><string>Basalt</string>
<key>CFBundleExecutable</key><string>Basalt</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>`);
}
await build({absWorkingDir:root,entryPoints:["src/native/host.ts"],outfile:"dist/native.cjs",platform:"node",format:"cjs",bundle:true,external:["electron"]});
run(electron,["dist/native.cjs"],{...process.env,BASALT_AGENT_BIN:process.env.BASALT_AGENT_BIN || path.resolve(root,"../target/debug",name)});
