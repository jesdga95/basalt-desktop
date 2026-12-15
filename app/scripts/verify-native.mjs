// Verify the final executable, including the bytes selected by the SSH installer.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, cpSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { once } from "node:events";
import { setTimeout as sleep } from "node:timers/promises";
import { root } from "./build.mjs";

const mac=process.platform==="darwin";
const profile=process.argv.includes("--release")?"release":"debug";
const dir=join(root,"native","target",profile);
const bundle=join(dir,"Basalt.app");
const file=mac?join(bundle,"Contents","MacOS","Basalt"):join(dir,process.platform==="win32"?"basalt-desktop.exe":"basalt-desktop");
const readJSON=p=>JSON.parse(readFileSync(p,"utf8"));
const forbidden=/electron|chromium|libnode|node\.framework|\.asar\b/i;
for(const dep of Object.keys(readJSON(join(root,"package-lock.json")).packages))assert(!forbidden.test(dep),dep);
const bin=readFileSync(file);
const assets=join(root,"resources","bin");
const sums=readJSON(join(assets,"manifest.json"));
const required=["linux-x64","macos-arm64","macos-x64"];
if(process.argv.includes("--all")||existsSync(join(assets,"windows-x64")))required.push("windows-x64");
for(const platform of required){
  const key=platform+"/basalt-manager"+(platform==="windows-x64"?".exe":"");
  const bytes=readFileSync(join(assets,key));
  assert.equal(createHash("sha256").update(bytes).digest("hex"),sums[key]);
  assert(bin.includes(bytes),"Missing embedded "+key);
  console.log("Verified embedded",key);
}
if(mac){
  for(const path of readdirSync(bundle,{recursive:true}))assert(!forbidden.test(path),path);
  const libs=execFileSync("otool",["-L",file],{encoding:"utf8"});
  assert(!forbidden.test(libs),"Unexpected runtime linked");
  execFileSync("codesign",["--verify","--strict",bundle]);
  if(process.argv.includes("--launch")){
    const temp=mkdtempSync(join(tmpdir(),"basalt-standalone-"));
    let app;
    try{
      const isolated=join(temp,"Basalt.app");
      cpSync(bundle,isolated,{recursive:true});
      const env={HOME:temp,TMPDIR:temp,PATH:"/usr/bin:/bin",BASALT_NATIVE_PROFILE:join(temp,"profile")};
      for(const name of ["node","electron"])assert(!env.PATH.split(":").some(p=>existsSync(join(p,name))));
      app=spawn(join(isolated,"Contents","MacOS","Basalt"),[],{env,cwd:temp,stdio:["ignore","ignore","inherit"]});
      const exited=once(app,"exit");
      let agent=false;
      for(let i=0;i<32;i++){
        await sleep(250);
        assert.equal(app.exitCode,null,"The app exited during startup");
        assert.equal(app.signalCode,null,"The app crashed during startup");
        const rows=execFileSync("ps",["-axo","pid=,ppid=,comm="],{encoding:"utf8"}).trim().split("\n").map(s=>s.trim().match(/^(\d+)\s+(\d+)\s+(.+)$/)).filter(Boolean);
        const children=new Set([app.pid]);
        for(let n=0;n<rows.length;n++){
          const count=children.size;
          for(const [,pid,ppid,cmd] of rows)if(children.has(+ppid)){
            assert(!forbidden.test(cmd)&&!/(^|\/)node$/.test(cmd),"Unexpected runtime process");
            children.add(+pid);
            if(cmd.endsWith("basalt-agent"))agent=true;
          }
          if(count===children.size)break;
        }
        if(agent&&i>=14)break;
      }
      assert(agent,"The isolated app did not start its embedded Agent");
      console.log("Verified isolated native startup with the embedded Agent and no JS runtime on PATH");
      app.kill("SIGTERM");
      await exited;
    }finally{
      if(app&&app.exitCode===null&&app.signalCode===null)app.kill("SIGTERM");
      rmSync(temp,{recursive:true,force:true});
    }
  }
}
console.log("Verified",file,bin.length,"bytes");
