const machine = {id:"fixture",fingerprint:"a".repeat(64),sshTarget:"studio.local",kind:"ssh",name:"Studio PC",host:"studio.local"}
const folder = {id:"demo",path:"/work/demo",name:"playground"}
const chat = {title:"Release checklist",updated:Date.now(),folder,id:"demo"}
const question = "How is my server doing?"
const reply = "The engine is running and the model is ready. You can start a conversation."
const exchange = [{role:"user",content:question},{role:"assistant",content:reply}]
const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="480" height="400"><rect width="480" height="400" fill="#fff0d8"/><circle cx="120" cy="140" r="80" fill="#ff5522"/><circle cx="360" cy="140" r="80" fill="#1188ff"/><text x="60" y="310" font-family="Arial" font-size="36" fill="#223344">Red and blue</text></svg>'
const path = "/a/v1/folders/demo"
const answers = {
  "/m/v1/server":{state:"running"}, "/m/v1/config":{text:'{"models":[{"alias":"demo","model":"/models/demo.basalt"}]}'},
  "/m/v1/engine":{active:"v0.7.3"}, "/m/v1/setup":{state:"idle",lanes:[]},
  "/a/v1/folders":{folders:[folder]}, "/a/v1/chats":{chats:[chat]}, "/a/v1/chats/demo":{...chat,turns:[{role:"user",content:"What should we test?"},{role:"assistant",content:"Start with a clean profile."}]},
  "/a/v1/salty/suggest":{suggestions:[question,"What should I try next?"]},
  "/a/v1/hello":{}, [path+"/tree"]:{entries:["notes.txt","colors.svg"].map(path=>({path,dir:false}))},
  [path+"/file?path=notes.txt"]:{text:"Review the release\nCheck the model list.\n"},
  [path+"/file?path=colors.svg&bytes=true"]:{mime:"image/svg+xml",size:Buffer.byteLength(svg),base64:Buffer.from(svg).toString("base64")},
  [path+"/file?path=colors.svg"]:{text:svg}, [path+"/git"]:{branch:"main",staged:[],unstaged:[]}
}
module.exports = {machine,answers,frame:{engine:{model:"demo"},models:[{id:"demo",status:{value:"loaded"}}]},exchange,
  long:Array.from({length:12},(_,i)=>[{role:"user",content:question+" "+(i+1)},exchange[1]]).flat()}
