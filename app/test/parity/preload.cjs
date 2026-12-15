const {contextBridge,ipcRenderer}=require("electron")
const fixture=ipcRenderer.sendSync("fixture")
const page=fixture.pages[new URL(location.href).searchParams.get("scene")]
const {machine,machines,peeks,dirty}=fixture
const answers={...fixture.answers,...page?.answers}
const frame=page?page.frame:fixture.frame
const listeners=[]
let empty=false
ipcRenderer.on("empty",()=>{empty=true})
ipcRenderer.on("dirty",()=>{answers["/a/v1/folders/demo/git"]=dirty})
ipcRenderer.on("turns",(_,turns,streaming)=>{
  for(const f of listeners) {
    f({type:"turns",chat:"salty",from:0,len:turns.length,turns})
    f({type:"status",chat:"salty",streaming})
  }
})
let measured=0, stopBenchmark
async function request(method,path,body) {
  if(method==="POST" && path==="/v1/chat/completions" && page){
    const row=Object.values(fixture.benchmark.rows)[measured++]
    if(measured===3)return new Promise((_,reject)=>{stopBenchmark=()=>reject(Error("Cancelled"))})
    return {timings:{predicted_n:row.n,predicted_per_second:row.tps,prompt_n:64,prompt_per_second:512}}
  }
  if(method==="POST" && path==="/m/v1/config/check")return answers[path]
  if(method==="POST" && path==="/m/v1/models/fit" && page){
    if(page.measuring && body.entry && !body.background)return new Promise(()=>{})
    return page.fits[body.model]
  }
  if(method==="POST" && path==="/a/v1/folders") return answers[path].folders.find(f=>f.path===body.path)
  if(method==="POST" && path==="/a/v1/chats/demo/title") return {title:answers["/a/v1/chats/demo"].title}
  if(method==="POST" && path==="/a/v1/chats" && body.ephemeral) return {id:"salty"}
  if(path==="/a/v1/chats/salty/send") {ipcRenderer.send("question",body.text); return {}}
  if(method==="DELETE" && path==="/a/v1/chats/salty") return {}
  if(empty && path.endsWith("/git"))throw Error("not a git repository")
  if(empty && path.includes("/tree?"))return {entries:[]}
  if(path.endsWith("/file?path=missing.txt"))throw Error("This file is unavailable.")
  if(method==="POST" && path.endsWith("/git/message"))return answers[path]
  const key=path.includes("/file?")||path.includes("tree?path=src")?path:path.split("?")[0]
  if(method==="GET" && Object.hasOwn(answers,key) || key==="/a/v1/salty/suggest") return answers[key]
  ipcRenderer.send("unhandled",method,path)
  throw Error("Missing fixture "+method+" "+path)
}
contextBridge.exposeInMainWorld("basalt",{
  window:{platform:"darwin",isFullScreen:async()=>false,onFullScreen:()=>()=>{}},
  preview:{put:async html=>ipcRenderer.invoke("preview",html)},
  pair:{gpu:async()=>false},
  machines:{current:async()=>machine,list:async()=>machines,peek:async id=>peeks[id]},
  manager:{request,abort:async()=>stopBenchmark?.(),onStream:(f,g)=>{g({state:"open"}); if(frame)f({type:"state",data:frame})
    if(page?.logs)f({type:"log",lines:page.logs})
    if(page?.transfer)f(page.transfer)
    return ()=>{}}},
  agent:{request,onEvent:f=>{listeners.push(f);return ()=>{}},onStream:()=>()=>{}}
})
