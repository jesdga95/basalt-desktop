// Runs inside the renderer, after layout and font loading.
module.exports = function measure(selectors) {
  const rect = e => {
    const {x,y,width,height}=e.getBoundingClientRect()
    return [x,y,width,height]
  }
  const fields = ("display position visibility opacity pointerEvents cursor overflowX overflowY flexDirection flexGrow flexShrink alignItems justifyContent gap padding margin border borderRadius boxShadow backgroundColor backgroundImage color fontFamily fontSize fontWeight lineHeight letterSpacing textAlign whiteSpace stroke strokeWidth fill transform").split(" ")
  const nodes=[]
  function walk(e,parent,shown) {
    const s=getComputedStyle(e)
    if(s.display==="none")return
    const box=rect(e), visible=shown && s.visibility==="visible" && Number(s.opacity)>0
    const index=nodes.length
    const attrs=Object.fromEntries([...e.attributes].filter(a=>!["style","src","href"].includes(a.name)).map(a=>[a.name,a.value]))
    const style=Object.fromEntries(fields.map(k=>[k,s[k]]))
    const text=[...e.childNodes].filter(n=>n.nodeType===3 && n.textContent.trim()).map(n=>{
      const r=document.createRange();r.selectNodeContents(n)
      return {value:n.textContent,rect:rect(r)}
    })
    nodes.push({parent,tag:e.localName,attrs,box,visible,style,text,
      value:e.matches("textarea,input")?e.value:undefined,focus:document.activeElement===e,scroll:[e.scrollLeft,e.scrollTop,e.scrollWidth,e.scrollHeight],
      control:e.matches("button,input,textarea,select,a,[role=button],[tabindex]"),svg:e.localName==="svg"?e.outerHTML:undefined})
    for(const child of e.children)walk(child,index,visible)
  }
  walk(document.body,null,true)
  const anchors={}
  for(const [name,selector] of Object.entries(selectors)) {
    const e=document.querySelector(selector)
    if(e?.checkVisibility({opacityProperty:true,visibilityProperty:true})) anchors[name]=rect(e)
  }
  return {width:innerWidth,height:innerHeight,scale:devicePixelRatio,anchors,nodes}
}
