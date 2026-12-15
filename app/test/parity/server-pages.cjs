// One set of Manager replies for Electron, the native preview and the interaction replays.
const gib = 1024 ** 3
const catalog = [
  ["Qwen4-35B-A3B", "Qwen4 35B A3B", ["text","image"], 1048576, 20, 91],
  ["Gemma-4-12B", "Gemma 4 12B", ["text","image","audio"], 262144, 8, 112],
  ["Mistral-24B", "Mistral 24B", ["text"], 131072, 14, 76],
  ["Atlas-32B", "Atlas 32B", ["text","video"], 131072, 19, 61],
  ["Orchid-70B", "Orchid 70B", ["text"], 65536, 38, 32],
  ["Cedar-110B", "Cedar 110B", ["text"], 65536, 68, 21],
]
const models = catalog.map(([id,name,input,maxContext])=>({id,name,input,maxContext,repo:"fixture/"+id}))
const local = models.slice(0,2).map(({id})=>({model:id,path:"/models/"+id+".basalt",file:id+".basalt",size:8*gib}))
local.push({name:"Local pack",file:"custom.basalt",path:"/models/custom.basalt",size:6*gib})
const hardware = {gpus:[
  {name:"NVIDIA GeForce RTX 5090",vram_mib:32768,used_mib:21440,util:74,power_w:384,temp_c:61,engine_mib:21000},
  {name:"NVIDIA GeForce RTX 5060 Ti",vram_mib:16384,used_mib:512,util:0,power_w:14,temp_c:32}],
  cpu:"AMD Ryzen 9 9950X",cores:16,cpu_load:18,ram_total_mib:98304,ram_used_mib:18645,engine_ram_mib:3800,
  disk:{free_mib:804000,total_mib:2000000}}
const card = {device:0,visible:0,role:"main",free:30*gib,total:32*gib,reserve:gib,weights:12*gib,
  kv:{bytes:4*gib,per_token:4096,full:4*gib},workspace:gib,runtime:gib,vision:0,
  experts:{count:6,full:6,bytes:2*gib,share:1},used:20*gib}
const fits = Object.fromEntries(models.map(({id,maxContext},i)=>[id,{
  cards:[{visible:0,name:hardware.gpus[0].name}],from:i<2?"here":"stub",entry:{kv:"int8"},
  memory:{cards:[card],context:maxContext,kv:"int8",verdict:i===5?"no":i===4?"ram":"fits",
    host:{experts:0,expert_bytes:0,ple:0,pinned:0,total:0,available:64*gib},
    largest_context:{int8:{fits:maxContext,starts:maxContext}}}}]))
const legacy = Object.fromEntries(models.map(({id})=>[id,{update:"Update the engine to see the fit"}]))
const answers = {
  "/m/v1/models":{catalog:{models},local,paused:[{file:"Atlas-32B.basalt",done:5*gib}]},
  "/m/v1/config":{text:JSON.stringify({models:[{alias:"qwen4",model:local[0].path}]})},
  "/m/v1/recommend":{setups:catalog.map(([model,,,,pack_gib])=>({model,pack_gib}))},
  "/m/v1/speeds":{speeds:catalog.map(([id,,,,,tps])=>({model:id.toLowerCase(),quant:"NVFP4",tps,runs:3}))},
  "/m/v1/hardware":hardware,"/m/v1/server":{state:"running"},
  "/m/v1/engine":{active:"v0.7.3",running:"v0.7.3",keep:2,previous:"v0.7.2",installed:[{tag:"v0.7.3"},{tag:"v0.7.2"}]},
  "/m/v1/engine/releases":[{tag:"v0.7.3",date:"2026-12-11",notes:"Qwen4 support"},{tag:"v0.7.2",date:"2026-12-03"},{tag:"v0.7.1",pick:{size:84000000}}],
  "/m/v1/engine/doctor":{ok:true,lines:[]},
}
const requests = [84,72,88].map((decode_tok_s,i)=>({time:1765543500-i*80,path:"/v1/chat/completions",
  prompt_tokens:[8192,2048,768][i],reused:[2048,1024,0][i],output_tokens:120+i*23,prompt_ms:800,
  decode_tok_s,drafts_accepted:36+i,drafts_offered:50}))
const frame = {engine:{model:local[0].file,gpu_weight_bytes:20*gib,host_weight_bytes:2*gib},
  hardware_static:{gpus:hardware.gpus},live:{state:"writing",tok_s:92},best:{decode:{tok_s:104}},
  models:[{id:"qwen4",status:{value:"loaded"}}],requests,slots:[{id:0,state:"decode",ctx_used:8192,tok_s:92},{id:1,state:"idle"}]}
const logs = [{text:"Opening the engine",source:"manager"},{text:"Model ready",source:"engine"}]
const base = {answers,frame,fits,logs}
const stopped = state => ({...base,frame:null,answers:{...answers,"/m/v1/engine":{...answers["/m/v1/engine"],running:null},"/m/v1/server":{state,...(state==="failed"?{error:"The model file could not be opened."}:{})}}})
const doctor = {ok:true,lines:[{level:"ok",label:"GPU driver",value:"Ready"},{level:"warn",label:"Models folder",fix:"Choose a folder with more free space.",detail:"/models"}]}
module.exports = {
  "models-catalog":base, "models-legacy":{...base,fits:legacy},
  "models-transfer":{...base,transfer:{id:"Mistral-24B.basalt",type:"download",repo:models[2].repo,file:"Mistral-24B.basalt",state:"running",total:10000000000,done:3400000000,rate:82000000}},
  "engine-running":base, "engine-idle":{...base,frame:{engine:{},requests:[],slots:[],models:[]}},
  "engine-asleep":{...base,frame:{...frame,live:{},requests:[],slots:[],models:[{...frame.models[0],asleep:true}]}},
  "engine-experts":{...base,frame:{...frame,engine:{...frame.engine,expert_slots:32,expert_total:40},requests:requests.map(r=>({...r,hit_rate:0.92,pcie_share:0.25}))}},
  "engine-stopped":stopped("stopped"), "engine-starting":stopped("starting"), "engine-failed":stopped("failed"),
  "engine-empty":{...stopped("stopped"),answers:{...stopped("stopped").answers,"/m/v1/config":{text:"{}"}}},
  "engine-doctor":{...stopped("stopped"),answers:{...stopped("stopped").answers,"/m/v1/engine/doctor":doctor}},
  "engine-versions":{...stopped("stopped"),answers:{...stopped("stopped").answers,"/m/v1/hardware":null}},
}

// Model dialogs exercise both presentations of the same plan, including hosts with many GPUs.
function dialogPage(count, variant) {
  const gpus = Array.from({length:Math.max(2,count)},(_,index)=>({...hardware.gpus[index%2],index}))
  const entry={alias:"qwen4",model:local[0].path,kv:"int8","max-context":1048576,gpu:Array.from({length:count},(_,i)=>i).join(","),...(count>1?{"gpu-mode":"peer"}:{})}
  const cards=gpus.slice(0,count).map((g,i)=>({...card,visible:i,device:i,total:g.vram_mib*1024**2,free:(g.vram_mib-1024)*1024**2,
    role:i?"peer":"main",used:(i?10:20)*gib,weights:(i?4:12)*gib,kv:{...card.kv,full:6*gib,bytes:2*gib},
    experts:{count:6,full:5,bytes:2*gib},reclaimed:i?0:21*gib}))
  const plan={...fits[models[0].id],entry,cards:gpus.map((g,visible)=>({...g,visible})),
    kv:{default:"fp16",supported:["fp16","int8","nvfp4","k8v4","k8v5"],experimental:["k8v5"]},
    memory:{...fits[models[0].id].memory,verdict:"ram",cards,experts:{total:12*count},
      host:{total:18*gib,available:95*gib,experts:6*count,expert_bytes:17*gib,pinned:gib,ple:0,ple_mode:"ssd"},
      largest_context:{fp16:{starts:1048576,fits:493568},int8:{starts:1048576,fits:898048},k8v4:{starts:1048576,fits:1048576}}}}
  const answer=variant==="update"?legacy[models[0].id]:variant==="refused"?{error:"gpu-mode peer: gpu names one card"}:plan
  return {...base,measuring:variant==="loading",answers:{...answers,"/m/v1/hardware":{...hardware,gpus},"/m/v1/config":{text:JSON.stringify({models:[entry]})}},
    fits:{...fits,[models[0].id]:answer}}
}
for(const n of [1,2,4,8]){
  module.exports["model-dialog-"+n]=dialogPage(n)
  module.exports["fit-dialog-"+n]=dialogPage(n)
}
for(const state of ["loading","update","refused","menu"])module.exports["model-dialog-"+state]=dialogPage(1,state)
module.exports["engine-download"]={...module.exports["engine-versions"],transfer:{id:"engine-v0.7.1",type:"job",state:"running",step:"download",total:100,done:42}}
module.exports["agent-dialog"]=base
module.exports["agent-dialog-menu"]=base
