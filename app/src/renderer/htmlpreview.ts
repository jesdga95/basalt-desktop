// The Files panel's HTML preview: a page of the chat folder with its relative stylesheets, scripts and images inlined,
// read through the agent's file read and only from inside the folder. Anything else (a URL, an absolute path, a path
// that climbs out of the folder) is left as it is, and the preview's CSP blocks it.

/** A reference `ref` in a file in folder `dir`, as a folder-relative path; null when it is not a file of the folder. */
export function resolveRel(dir: string, ref: string): string | null {
  const r = ref.trim().replace(/[?#].*$/, "");
  if (!r || /^[a-z][a-z0-9+.-]*:/i.test(r) || r.startsWith("/") || r.startsWith("\\")) return null;
  const out = dir ? dir.split("/").filter(Boolean) : [];
  for (const part of decodeURIComponent(r).split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") { if (!out.length) return null; out.pop(); } else out.push(part);
  }
  return out.length ? out.join("/") : null;
}

const dirOf = (p: string): string => (p.includes("/") ? p.slice(0, p.lastIndexOf("/")) : "");

export interface Reader { text(path: string): Promise<string>; dataUrl(path: string): Promise<string> }

/** A stylesheet's url(...) references to files of the folder, as data URLs. */
export async function inlineCss(css: string, cssPath: string, read: Reader): Promise<string> {
  const refs = [...css.matchAll(/url\(\s*(['"]?)([^'")]+)\1\s*\)/g)];
  let out = css;
  for (const m of refs) {
    const p = resolveRel(dirOf(cssPath), m[2]);
    if (!p) continue;
    const url = await read.dataUrl(p).catch(() => "");
    if (url) out = out.split(m[0]).join(`url("${url}")`);
  }
  return out;
}

/** The page at `path` with its folder's stylesheets, scripts and images inlined. */
export async function inlinePage(html: string, path: string, read: Reader): Promise<string> {
  const doc = new DOMParser().parseFromString(html, "text/html");
  const dir = dirOf(path);
  for (const l of [...doc.querySelectorAll<HTMLLinkElement>('link[rel~="stylesheet"][href]')]) {
    const p = resolveRel(dir, l.getAttribute("href") || "");
    if (!p) continue;
    const css = await read.text(p).catch(() => null);
    if (css == null) continue;
    const st = doc.createElement("style");
    st.textContent = await inlineCss(css, p, read);
    l.replaceWith(st);
  }
  for (const s of [...doc.querySelectorAll<HTMLScriptElement>("script[src]")]) {
    const p = resolveRel(dir, s.getAttribute("src") || "");
    if (!p) continue;
    const js = await read.text(p).catch(() => null);
    if (js == null) continue;
    s.removeAttribute("src");
    s.textContent = js;
  }
  for (const i of [...doc.querySelectorAll<HTMLElement>("img[src], source[src], video[poster]")]) {
    const attr = i.hasAttribute("poster") ? "poster" : "src";
    const p = resolveRel(dir, i.getAttribute(attr) || "");
    if (!p) continue;
    const url = await read.dataUrl(p).catch(() => "");
    if (url) i.setAttribute(attr, url);
  }
  for (const st of [...doc.querySelectorAll("style")]) st.textContent = await inlineCss(st.textContent || "", path, read);
  return `<!DOCTYPE html>\n${doc.documentElement.outerHTML}`;
}
