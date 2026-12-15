const machine = {id:"fixture",fingerprint:"a".repeat(64),sshTarget:"studio.local",kind:"ssh",name:"Studio PC",host:"studio.local"}
const folder = {id:"demo",path:"/work/demo",name:"playground"}
const chat = {title:"Release checklist",updated:Date.now(),folder,id:"demo"}
const chats = [chat,
  {...chat,id:"notes",title:"Review the model settings for the shared GPU server"},
  {...chat,id:"planning",title:"Plan the next release",updated:chat.updated-86400000},
  {...chat,id:"setup",title:"Set up the workspace",updated:chat.updated-7*86400000}]
const machines = [machine,{id:"local",kind:"local",name:"This Mac",fingerprint:"b".repeat(64)},{id:"lab",kind:"ssh",sshTarget:"lab.local",name:"Lab server",fingerprint:"c".repeat(64)}]
const peeks = {local:{state:"stopped"},lab:{state:"offline"}}
const question = "How is my server doing?"
const reply = "The engine is running and the model is ready. You can start a conversation."
const exchange = [{role:"user",content:question},{role:"assistant",content:reply}]
const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="480" height="400"><rect width="480" height="400" fill="#fff0d8"/><circle cx="120" cy="140" r="80" fill="#ff5522"/><circle cx="360" cy="140" r="80" fill="#1188ff"/><text x="60" y="310" font-family="Arial" font-size="36" fill="#223344">Red and blue</text></svg>'
const path = "/a/v1/folders/demo"
const answers = {
  "/a/v1/settings":{tool_rounds:0,subagent_rounds:12,command_timeout_s:300,command_output_kb:16,subagents:true,subagents_edit:false,read_agents_md:true,system_prompt:""},
  "/m/v1/server":{state:"running"}, "/m/v1/config":{text:'{"models":[{"alias":"demo","model":"/models/demo.basalt"}]}'},
  "/m/v1/models":{catalog:{models:[]},local:[],paused:[]}, "/m/v1/recommend":{setups:[]}, "/m/v1/speeds":{speeds:[]},
  "/m/v1/engine/releases":[], "/m/v1/engine/doctor":{checks:[]}, "/m/v1/hardware":{gpus:[]},
  "/m/v1/engine":{active:"v0.7.3",installed:[]}, "/m/v1/setup":{state:"idle",lanes:[]},
  "/a/v1/folders":{folders:[folder]}, "/a/v1/chats":{chats}, "/a/v1/chats/demo":{...chat,turns:[{role:"user",content:"What should we test?"},{role:"assistant",content:"Start with a clean profile."}]},
  "/a/v1/salty/suggest":{suggestions:[question,"What should I try next?"]},
  "/a/v1/hello":{}, [path+"/tree"]:{entries:[...["notes.txt","colors.svg","demo.html","large.png","missing.txt","sample.png"].map(path=>({path,dir:false})),{path:"src",dir:true}]},
  [path+"/file?path=notes.txt"]:{text:"Review the release\nCheck the model list.\n"},
  [path+"/file?path=colors.svg&bytes=true"]:{mime:"image/svg+xml",size:Buffer.byteLength(svg),base64:Buffer.from(svg).toString("base64")},
  [path+"/file?path=colors.svg"]:{text:svg}, [path+"/git"]:{branch:"main",staged:[],unstaged:[],head:true,remote:true,upstream:"origin/main",ahead:0,behind:0}
}
const hash="1234567890abcdef1234567890abcdef12345678"
const dirty={...answers[path+"/git"],staged:[{path:"notes.txt",code:"M",added:1,removed:1}],unstaged:[{path:"src/lib.rs",code:"M",added:2,removed:0},{path:"colors.svg",code:"U",added:null,removed:null}]}
const branches={local:[{name:"main",current:true},{name:"feature/layout",current:false,ahead:2}],remote:["origin/main","origin/review"]}
const history={commits:[{hash,short:hash.slice(0,7),subject:"Review the release",body:"Update the checklist.",author:"Developer",when:Math.floor(Date.now()/1000)-3600,unpushed:true}],more:false}
const diff={diff:"@@ -1,2 +1,2 @@\n-Review\n+Review the release\n Check the model list.\n"}
const html='<!doctype html><style>body{background:#fff8e7;color:#282422;font:16px Arial;margin:24px}button{font:inherit;border:0;background:#ff7a3d;padding:8px 16px}</style><p>Preview ready</p><button onclick="this.textContent=123">Try it</button>'
// Small translucent PNG exercises the checkerboard and the image scale limit.
const png="iVBORw0KGgoAAAANSUhEUgAAAFAAAAA8CAYAAADxJz2MAAAAfklEQVR42u3QAQ0AIAwEsVnAAp7whCD8PQYQMJJecgZaWTOdr+4BBAgQIECAAAECBAgQIECAAAECBAgQIECAAAECBAgQIECAAAECBAgQ4JeNndN5gAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAnx+AUwKSfusQDk5AAAAAElFTkSuQmCC"
Object.assign(answers,{
 [path+"/tree?path=src&depth=1"]:{entries:[{path:"src/lib.rs",dir:false}]},
 [path+"/file?path=src%2Flib.rs"]:{text:"fn main() {}"},
 [path+"/file?path=demo.html"]:{text:html},
 [path+"/file?path=sample.png&bytes=true"]:{mime:"image/png",base64:png,size:Buffer.byteLength(png,"base64")},
 [path+"/file?path=large.png&bytes=true"]:{too_large:true,size:18000000},
 [path+"/git/branches"]:branches,[path+"/git/commits"]:history,[path+"/git/commits/"+hash]:{files:dirty.staged},
 [path+"/git/diff"]:diff,[path+"/git/commits/"+hash+"/diff"]:diff,
 [path+"/git/message"]:{message:"Update the release checklist"}
})
const tool = (id,name,args)=>({id,type:"function",function:{name,arguments:JSON.stringify(args)}})
const activity = [
 {role:"user",content:"Can qwen4 use both GPUs?"},
 {role:"assistant",reasoning:"Check the hardware and the model documentation.",content:"",tool_calls:[
   tool("lookup","search_docs",{query:"multi GPU tensor split configuration"}),
   tool("read","read_doc",{path:"configuration/gpus.md"}),
   tool("model","search_docs",{query:"qwen4 cards gpu support"})]},
 {role:"tool",tool_call_id:"lookup",content:"See configuration/gpus.md for multi-GPU settings."},
 {role:"tool",tool_call_id:"read",content:"Two GPU modes are available."},
 {role:"tool",tool_call_id:"model",content:"This model supports two cards."},
 {role:"assistant",reasoning:"Summarize the supported modes.",took:5,content:"Yes — qwen4 is qwen4-35B-A3B, and the docs say it runs on two cards in both `peer` and `split` modes.\n\nRight now it’s on GPU 0 (the 5090, 21 GiB used) while the 5060 Ti sits idle."}
]
const configReply = value => [exchange[0],{role:"assistant",content:"~~~json\n"+JSON.stringify(value,null,2)+"\n~~~"}]
const entryReply = configReply({alias:"demo",context:8192})
const wholeReply = configReply({models:[]})
const benchmark = {
  model:"qwen4",gpu:"RTX 5090 + RTX 5060 Ti",cpu:"",build:"",at:1797076800000,
  rows:{conv:{tps:92.5,n:1150,est:false},struct:{tps:120.2,n:7100,est:false},
    prose:{tps:84.6,n:1200,est:false},prefill:{tps:12345,n:16700,est:false}}
}
module.exports = {benchmark,pages:{...require("./server-pages.cjs"),...require("./settings.cjs").pages},entryReply,wholeReply,activity,machine,machines,peeks,answers,dirty,frame:{engine:{model:"demo"},models:[{id:"demo",status:{value:"loaded"},reasoning:{default_effort:"high",supported_efforts:["max","xhigh","high","medium","low","minimal","none"]}}]},exchange,
  long:Array.from({length:12},(_,i)=>[{role:"user",content:question+" "+(i+1)},exchange[1]]).flat()}
