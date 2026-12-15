const {contextBridge,ipcRenderer}=require("electron")
const {machine,answers,frame}=ipcRenderer.sendSync("fixture")
const listeners=[]
ipcRenderer.on("turns",(_,turns,streaming)=>{
  for(const f of listeners) {
    f({type:"turns",chat:"salty",from:0,len:turns.length,turns})
    f({type:"status",chat:"salty",streaming})
  }
})
async function request(method,path,body) {
  if(method==="POST" && path==="/a/v1/chats/demo/title") return {title:answers["/a/v1/chats/demo"].title}
  if(method==="POST" && path==="/a/v1/chats" && body.ephemeral) return {id:"salty"}
  if(path==="/a/v1/chats/salty/send") {ipcRenderer.send("question",body.text); return {}}
  if(method==="DELETE" && path==="/a/v1/chats/salty") return {}
  const key=path.includes("/file?")?path:path.split("?")[0]
  if(method==="GET" && Object.hasOwn(answers,key) || key==="/a/v1/salty/suggest") return answers[key]
  ipcRenderer.send("unhandled",method,path)
  throw Error("Missing fixture "+method+" "+path)
}
contextBridge.exposeInMainWorld("basalt",{
  window:{platform:"darwin",isFullScreen:async()=>false,onFullScreen:()=>()=>{}},
  pair:{gpu:async()=>false},
  machines:{current:async()=>machine,list:async()=>[machine],peek:async()=>answers["/m/v1/server"]},
  manager:{request,abort:async()=>{},onStream:(f,g)=>{g({state:"open"}); f({type:"state",data:frame});return ()=>{}}},
  agent:{request,onEvent:f=>{listeners.push(f);return ()=>{}},onStream:()=>()=>{}}
})
