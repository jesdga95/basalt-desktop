// The Files panel's HTML preview: a page the renderer assembled (its relative assets inlined) is served from its own
// scheme with a CSP that blocks every network request, so the page can run its scripts but cannot reach the internet,
// the box or the app. The renderer shows it in an iframe sandboxed to scripts only. A page served from the app's own
// origin (srcdoc, blob:) would inherit the app's CSP instead, which allows no inline script.
import { protocol, type WebContents } from "electron";
import { randomUUID } from "node:crypto";

export const PREVIEW_SCHEME = "basalt-preview";
const CSP = "default-src 'none'; img-src data: blob:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; font-src data:; media-src data: blob:";
/** The pages shown lately, by id; the oldest go once there are more than this. */
const KEEP = 8;
const pages = new Map<string, string>();

/** Before the app is ready: the scheme is a standard, secure one, so each page has its own opaque origin. */
export function registerPreviewScheme(): void {
  protocol.registerSchemesAsPrivileged([{ scheme: PREVIEW_SCHEME, privileges: { standard: true, secure: true } }]);
}

/** Once ready: serve the kept pages, each with the CSP. */
export function servePreviews(): void {
  protocol.handle(PREVIEW_SCHEME, (req) => {
    const html = pages.get(new URL(req.url).hostname);
    if (html == null) return new Response("Gone", { status: 404 });
    return new Response(html, { headers: { "content-type": "text/html; charset=utf-8", "content-security-policy": CSP, "x-content-type-options": "nosniff" } });
  });
}

/** Keep a page and return the URL it is served at. */
export function putPreview(html: string): string {
  const id = randomUUID();
  pages.set(id, String(html));
  while (pages.size > KEEP) pages.delete(pages.keys().next().value as string);
  return `${PREVIEW_SCHEME}://${id}/`;
}

/** A preview frame never navigates away from its page (a link inside it goes nowhere). */
export function guardFrames(wc: WebContents): void {
  wc.on("will-frame-navigate", (e) => {
    if (!e.isMainFrame && !e.url.startsWith(`${PREVIEW_SCHEME}:`)) e.preventDefault();
  });
}
