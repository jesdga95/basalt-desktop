// Isolated Manager replies, shared by the Electron and GPUI settings windows.
const servers = require("./server-pages.cjs")
const main = servers["models-catalog"]
const hardware = main.answers["/m/v1/hardware"]
const local = main.answers["/m/v1/models"].local.map((p,i)=>({...p,dir:"/models",writable:i!==2}))
const now = Math.floor(Date.now()/1000)
const config = {path:"/etc/basalt/basalt_config.json",schema:true,valid:true,problems:[],
  text:JSON.stringify({models:[{alias:"qwen4",model:local[0].path,context:16384}]},null,2)}
const answers = {
  ...main.answers,
  "/m/v1/settings":{port:8080,lan:false,engine_port:8081,engine_wrapper:[],engine_keep:3,model_dirs:[{path:"/models",writable:true}]},
  "/m/v1/config":config,
  "/m/v1/config/check":{valid:true,problems:[],diff:""},
  "/m/v1/config/history":[{id:"earlier",time:now-7200,size:257}],
  "/m/v1/models":{...main.answers["/m/v1/models"],local},
  "/m/v1/machine":{os:"linux",os_name:"Ubuntu",arch:"x86_64",cpu:hardware.cpu,cores:16,driver:"580.0",cuda:"13.0",problems:[]},
  "/m/v1/devices":[{name:"Desktop",id:"sample",created:now-3600,last_seen:now-600}],
  "/m/v1/share":{share_api:false,share_port:9090,share_key:false,addresses:[],models:[]},
  "/m/v1/storage":{conversations:[{path:"/cache/qwen4/conversations",files:1,bytes:2048}],
    drives:[{mount:"/",total_mib:2048000,free_mib:1024000,holds:["models"]}],
    hardware:{gpus:hardware.gpus.map((gpu,index)=>({...gpu,index,util_pct:gpu.util})),
      cpu:hardware.cpu,cores:hardware.cores,cpu_pct:hardware.cpu_load,ram_mib:hardware.ram_total_mib,ram_free_mib:hardware.ram_total_mib-hardware.ram_used_mib}}
}
const pages = {
  "settings-main":{...main,answers},
  "settings-empty":{...main,frame:null,answers:{...answers,"/m/v1/server":{state:"stopped"},"/m/v1/engine":{...answers["/m/v1/engine"],running:null},
    "/m/v1/config":{...config,text:"{}",schema:false},"/m/v1/config/history":[],"/m/v1/devices":[],
    "/m/v1/models":{...answers["/m/v1/models"],local:[]},"/m/v1/storage":{conversations:[],drives:[]}}}
}
for(const [name,scroll] of Object.entries({cache:720,hardware:1410,servers:1845,support:2710})){
  pages["settings-"+name]={...pages["settings-main"],scroll}
}
pages["settings-api"]={...pages["settings-main"],scroll:2648,answers:{...answers,
  "/m/v1/share":{share_api:true,share_port:9090,share_key:false,addresses:[{kind:"lan",interface:"Ethernet",address:"192.0.2.3"}],models:["qwen4","gemma"]}}}
const scenes = Object.fromEntries(Object.keys(pages).map(name=>[name,["settings",".s-config [data-save]"]]))
const anchors = {
  "settings-files":".s-files .h2","settings-hardware":".s-hw .h2","settings-hardware-rows":".s-hw .list",
  "settings-server-list":".s-servers .list","settings-servers":".s-servers .h2","settings-facts":".s-servers .facts",
  "settings-devices":".s-devices .h2",
  "settings-clear":".s-cache [data-confirm=clear]","conversation-cache-mib":".fld:has([data-lim=conversation-cache-mib])",
  "conversation-cache-disk-mib":".fld:has([data-lim=conversation-cache-disk-mib])","settings-add":".s-servers [data-add]",
  "settings-keep":".s-versions .fld:has([data-keep])","settings-port":".s-api .fld:has([data-sport])",
  "share_api":".s-api .mrow:first-child","share_key":".s-api [data-sharekey]","settings-support":".supportcard",
  "settings-folder":".s-top .mrow:first-child","settings-path":".s-top code","settings-change":"[data-dir]",
  "settings-engine":".s-top .mrow:last-child","settings-check":"[data-checkver]",
  "settings-config":".s-config > .h2:first-child","settings-file":".cfgline","settings-copy":"[data-copypath]",
  "settings-salty":"[data-askcfg]","settings-code":".s-config .code","settings-gutter":".s-config .gut",
  "settings-editor":".s-config textarea","settings-bar":".cfgbar","settings-checks":".cfgbar .checks",
  "settings-save":"[data-save]","settings-history":".s-config .h2:nth-last-child(2)","settings-version":"[data-ver]",
  "settings-no-history":".s-config .pnull","settings-cache":".s-cache .h2","settings-ram":".s-cache .mrow:first-child"
}
module.exports = {pages, scenes, anchors}
