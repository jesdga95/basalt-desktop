// Build-time tooling only. The desktop binary owns the window and the service session.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, renameSync, writeFileSync, readFileSync, existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";

export const root = fileURLToPath(new URL("../",import.meta.url));
const run = (cmd,args) => execFileSync(cmd,args,{cwd:root,stdio:"inherit"});
const platform = process.platform === "darwin" ? "macos" : process.platform === "win32" ? "windows" : "linux";
const target = platform+"-"+process.arch;
const ext = platform === "windows" ? ".exe" : "";
const at = (...parts) => path.join(root,...parts);
const copy = (source,dest) => {
  mkdirSync(path.dirname(dest),{recursive:true});
  copyFileSync(source,dest+".new");
  renameSync(dest+".new",dest);
};

function prepare() {
  const base = at("resources","bin");
  const manifest = path.join(base,"manifest.json");
  if(!existsSync(manifest)) throw new Error("Stage the platform builds and their manifest as described in docs/building.md.");
  const sums = JSON.parse(readFileSync(manifest,"utf8"));
  // Preserve the supplied digests of the other platforms. Only the binaries just built here get new ones.
  run("cargo",["build","--release","--locked","-p","basalt-agent","-p","basalt-manager"]);
  for(const kind of ["agent","manager"]) {
    const file = "basalt-"+kind+ext;
    const source = at("..","target","release",file);
    const key = target+"/"+file;
    const hash = createHash("sha256").update(readFileSync(source)).digest("hex");
    if(!existsSync(path.join(base,key)) || sums[key]!==hash) {
      copy(source,path.join(base,key));
      sums[key]=hash;
    }
  }
  const data=JSON.stringify(sums,null,2)+"\n";
  if(readFileSync(manifest,"utf8")!==data) writeFileSync(manifest,data);
}

export function build(release=false){
  prepare();
  run("cargo",["build","--manifest-path","native/Cargo.toml","--locked",...(release?["--release"]:[])]);
  const dir = at("native","target",release?"release":"debug");
  const binary = path.join(dir,"basalt-desktop"+ext);
  const output = at("release");
  if(release) mkdirSync(output,{recursive:true});
  if(platform!=="macos"){
    if(release && platform==="linux") run("tar",["-czf",path.join(output,"Basalt-"+target+".tar.gz"),"-C",dir,"basalt-desktop"]);
    if(release && platform==="windows") copy(binary,path.join(output,"Basalt-"+target+ext));
    return binary;
  }
  const bundle=path.join(dir,"Basalt.app");
  const contents=path.join(bundle,"Contents");
  const exe=path.join(contents,"MacOS","Basalt");
  copy(binary,exe);
  copy(at("build","icon.icns"),path.join(contents,"Resources","Basalt.icns"));
  const {version}=JSON.parse(readFileSync(at("package.json"),"utf8"));
  writeFileSync(path.join(contents,"Info.plist"),`<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.basaltllm.desktop</string>
<key>CFBundleName</key><string>Basalt</string>
<key>CFBundleExecutable</key><string>Basalt</string>
<key>CFBundleIconFile</key><string>Basalt.icns</string>
<key>CFBundleVersion</key><string>${version}</string>
<key>CFBundleShortVersionString</key><string>${version}</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>`);
  run("codesign",["--force","--sign","-",bundle]);
  if(release) run("hdiutil",["create","-ov","-format","UDZO","-volname","Basalt","-srcfolder",bundle,path.join(output,"Basalt-"+target+".dmg")]);
  return exe;
}
if(process.argv[1]===fileURLToPath(import.meta.url)) build(process.argv.includes("--release"));
