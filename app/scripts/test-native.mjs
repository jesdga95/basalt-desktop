// Always use an isolated loopback Manager, empty pack and stand-in engine.
import { build } from "esbuild";
import { spawn,execFileSync } from "node:child_process";
import { realpathSync,mkdtempSync,mkdirSync,writeFileSync,cpSync,rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join,resolve } from "node:path";
import { once } from "node:events";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

process.chdir(fileURLToPath(new URL("../",import.meta.url)));
execFileSync("cargo",["build","--locked","-p","basalt-manager","-p","basalt-agent","-p","basalt-fake-engine"],{stdio:"inherit"});
const bin = name => resolve("../target/debug",name+(process.platform==="win32"?".exe":""));
const root=mkdtempSync(join(realpathSync(tmpdir()),"basalt-native-"));
const path=(...parts)=>join(root,...parts);
const manager=bin("basalt-manager");
const env={...process.env, BASALT_AGENT_BIN:bin("basalt-agent"), BASALT_E2E_USER_DATA:path("profile"), E2E_HOST:path("host.cjs"), E2E_WORK_DIR:path("work"),BASALT_E2E_FOUND:"[]"};
const slots=await Promise.all([0,1].map(async()=>{const s=createServer();s.listen(0,"127.0.0.1");await once(s,"listening");return s}));
const [port,engine_port]=slots.map(s=>s.address().port);
for(const s of slots)s.close();
let child;
try {
  await build({entryPoints:["test/e2e/native-session.ts"],outfile:env.E2E_HOST,bundle:true,platform:"node",format:"cjs"});
  for(const folder of ["profile","work","data/engines/v9.0.1/bin","data/models","data/cuda/13.1.0.3"]) mkdirSync(path(folder),{recursive:true});
  cpSync(bin("basalt"),path("data/engines/v9.0.1/bin",process.platform==="win32"?"basalt.exe":"basalt"));
  writeFileSync(path("data/engines/active"),"v9.0.1");
  mkdirSync(path("data/engines/v9.0.1/docs/models"),{recursive:true});
  writeFileSync(path("data/engines/v9.0.1/docs/models/models.json"),JSON.stringify({models:[{id:"fake",name:"Fixture",input:["text"],maxContext:131072}]}));
  writeFileSync(path("data/cuda/13.1.0.3/.complete"),"");
  writeFileSync(path("data/models/fake.basalt"),"");
  writeFileSync(path("data/models/fake.basalt.part"),"fixture");
  writeFileSync(path("data/models/fake.basalt.part.ranges"),"fixture\n0 7 7\n");
  writeFileSync(path("data/basalt_config.json"),JSON.stringify({models:[{alias:"fake",model:path("data/models/fake.basalt")}]}));
  writeFileSync(path("data/manager.json"),JSON.stringify({port,engine_port,lan:false,name:"Test server",model_dirs:[{path:path("data/models"),writable:true}]}));
  writeFileSync(path("work/greet.txt"),"Hello world\n");
  const git = args => execFileSync("git",["-c","core.hooksPath="+path("empty-hooks"),...args],{cwd:path("work"),stdio:"pipe"});
  git(["init","--quiet"]);
  git(["add","greet.txt"]);
  git(["-c","user.name=Fixture","-c","user.email=fixture@example.invalid","commit","-m","Initial greeting"]);
  const args=["--data-dir",path("data")];
  child=spawn(manager,[...args,"serve"],{env,stdio:["ignore","ignore","inherit"]});
  for(let i=0;i<60;i++){
    if(child.exitCode!==null)throw new Error("Manager stopped.");
    try {
      const answer=execFileSync(manager,[...args,"code"],{env,encoding:"utf8",stdio:["ignore","pipe","ignore"]});
      const code=answer.match(/^\s*([A-Z0-9]{3} [A-Z0-9]{3} [A-Z0-9]{3})\s*$/m)?.[1];
      if(code){env.E2E_BOX_CODE=code;env.E2E_BOX_PORT=String(port);break}
    }catch{}
    await delay(150);
  }
  if(!env.E2E_BOX_CODE)throw new Error("The isolated Manager did not start.");
  const test=spawn("cargo",["test","--manifest-path","native/Cargo.toml","--locked","--test","session","--","--ignored","--nocapture"],{env,stdio:"inherit"});
  const [code]=await once(test,"close");process.exitCode=code??1;
}finally{
  if(child&&child.exitCode===null&&child.signalCode===null){child.kill("SIGTERM");await once(child,"exit")}
  rmSync(root,{recursive:true,force:true});
}
