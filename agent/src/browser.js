// Runs in a private world in the top frame. Only these actions are callable by the model.
(() => {
    if (!['https:', 'http:'].includes(location.protocol) || document.readyState === 'loading' || !document.body) return null;
    const url = location.href;
    const visible = el => {
        const r = el.getBoundingClientRect();
        return r.width && r.height && r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth &&
            !el.disabled && getComputedStyle(el).visibility === 'visible';
    };
    const writable = el => el instanceof HTMLInputElement && ['text','search'].includes(el.type) &&
        !el.readOnly && !el.autocomplete.match(/password|one-time-code|cc-|username/i);
    const allowed = el => el instanceof HTMLInputElement ? writable(el) :
        el instanceof HTMLAnchorElement ? ['http:', 'https:'].includes(el.protocol) && !el.hasAttribute('download') &&
            !el.username && !el.password && ['', '_self'].includes(el.target) : true;
    const label = el => {
        const text = el.getAttribute('aria-label') || el.innerText || el.placeholder || el.title || '';
        return el.localName + ' ' + text.trim().replace(/\s+/g, ' ').slice(0,100) + (typeof el.href === 'string' ? ' ' + el.href.slice(0,180) : '');
    };
    // References survive reorder and scrolling, but never transfer to a replacement node.
    const state = globalThis.refs ??= {ids:new WeakMap(), next:0, revision:0};
    if (!state.observer) {
        state.observer = new MutationObserver(() => state.revision++);
        state.observer.observe(document, {subtree:true,childList:true,characterData:true,attributes:true,
            attributeFilter:['aria-label','aria-labelledby','role','title','placeholder','alt','href','disabled','type']});
    }
    const revision = state.revision;
    const nodes = [];
    for (const el of document.querySelectorAll('a[href],button,input,[role="button"]')) {
        if (allowed(el) && visible(el)) {
            if (!state.ids.has(el)) state.ids.set(el, state.next++);
            nodes.push({el, id:state.ids.get(el), name:label(el), href:el.href});
        }
        if (nodes.length === 50) break;
    }
    globalThis.act = (action, index, text) => {
        if (location.href !== url) throw Error();
        if (action === 'scroll') {
            window.scrollBy({top: index * innerHeight * 0.8, behavior:'instant'});
            return true;
        }
        const {el, name, href} = nodes.find(n=>n.id===index);
        if (action === 'node') return el;
        if (revision !== state.revision) throw Error();
        if (!el.isConnected || !visible(el) || !allowed(el) || label(el) !== name || href !== el.href) throw Error();
        const r = el.getBoundingClientRect();
        const x = (Math.max(0,r.left)+Math.min(innerWidth,r.right))/2;
        const y = (Math.max(0,r.top)+Math.min(innerHeight,r.bottom))/2;
        const hit = document.elementFromPoint(x, y);
        if (!hit || !el.contains(hit)) throw Error();
        if (action === 'point') return {x, y};
        if (action === 'click') el.click();
        else if (action === 'fill' && writable(el)) {
            el.value = text;
            el.dispatchEvent(new Event('input',{bubbles:true}));
            el.dispatchEvent(new Event('change',{bubbles:true}));
        } else throw Error();
        return true;
    };
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    let text = '';
    for (let n, i=0; i<12000 && text.length<12000 && (n=walker.nextNode()); i++) {
        if (!n.data.trim() || n.parentElement.closest('script,style,textarea,select,[contenteditable]')) continue;
        range.selectNodeContents(n);
        const rect=range.getBoundingClientRect();
        if (rect.width && rect.bottom>0 && rect.top<innerHeight && rect.left<innerWidth && rect.right>0 &&
            getComputedStyle(n.parentElement).visibility === 'visible') text += n.data.trim().slice(0,12000-text.length) + '\n';
    }
    return {url:url.slice(0,2048),title:document.title.slice(0,200),controls:nodes.map(n=>n.name),ids:nodes.map(n=>n.id),revision,text};
})()
