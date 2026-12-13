// Drives the built app headless for the end-to-end smoke: `electron test/e2e/drive.cjs <plan.cjs> <shots dir>`.
// The plan exports an async function that gets { js, click, until, wait, shot, record } and walks the app like a person
// would. `record(dir)` captures frames until the function it returns is called; it resolves to the frame list
// (`list.txt`, in ffmpeg's concat format with each frame's real duration).
const { app, BrowserWindow } = require("electron");
const fs = require("node:fs");
const path = require("node:path");

const [planFile, shotsDir] = process.argv.slice(-2);
if (process.env.BASALT_E2E_USER_DATA) app.setPath("userData", process.env.BASALT_E2E_USER_DATA);
// a headless box has no keyring: the smoke stores its device token with a stand-in codec, never the real app
const { safeStorage } = require("electron");
safeStorage.isEncryptionAvailable = () => true;
safeStorage.encryptString = (s) => Buffer.from(`e2e:${s}`);
safeStorage.decryptString = (b) => b.toString().replace(/^e2e:/, "");
// the system folder dialog cannot be clicked headless: E2E_PICK_FOLDER stands in for what the person picks
if (process.env.E2E_PICK_FOLDER) require("electron").dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [process.env.E2E_PICK_FOLDER] });
require(path.join(__dirname, "../../dist/main.js"));

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

app.whenReady().then(async () => {
  let win = null;
  for (let i = 0; i < 100 && !win; i++) { win = BrowserWindow.getAllWindows()[0] || null; if (!win) await wait(100); }
  if (!win) throw new Error("no window");
  win.setSize(1440, 900);
  const wc = win.webContents;
  wc.on("console-message", (e) => { if (e.level === "error" || e.level === "warning") console.log(`[renderer ${e.level}] ${e.message}`); });
  if (wc.isLoading()) await new Promise((r) => wc.once("did-finish-load", r));
  const js = (code) => wc.executeJavaScript(code, true);
  // code in the Files panel's HTML preview (a frame of its own scheme), or null when none shows
  const frameJs = (code) => { const f = wc.mainFrame.framesInSubtree.find((x) => x.url.startsWith("basalt-preview:")); return f ? f.executeJavaScript(code) : Promise.resolve(null); };
  /** Waits until `code` is truthy in the page, at most `ms`; throws with `what` on timeout. */
  const until = async (code, what, ms = 30000) => {
    const end = Date.now() + ms;
    while (Date.now() < end) { if (await js(`!!(${code})`).catch(() => false)) return; await wait(250); }
    throw new Error(`timed out waiting for ${what}`);
  };
  const click = (selector) => js(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) throw new Error("no ${selector.replace(/"/g, "'")}"); el.click(); return true; })()`);
  /** The window as a PNG in the shots folder; with a selector, only that element's box and `pad` px around it, at the
   * page's zoom (zoom(2) renders as a 2x display does). */
  const shot = async (name, selector, pad = 12) => {
    await wait(400);
    const z = wc.getZoomFactor();
    if (selector) { await js(`document.querySelector(${JSON.stringify(selector)}).scrollIntoView({ block: "center", behavior: "instant" })`); await wait(300); }
    const r = selector ? await js(`(() => { const b = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: b.x, y: b.y, w: b.width, h: b.height }; })()`) : null;
    let img;
    if (r) {
      const [ww, wh] = win.getContentSize();
      const x = Math.max(0, Math.floor((r.x - pad) * z)), y = Math.max(0, Math.floor((r.y - pad) * z));
      img = await wc.capturePage({ x, y, width: Math.min(ww - x, Math.ceil((r.w + 2 * pad) * z)), height: Math.min(wh - y, Math.ceil((r.h + 2 * pad) * z)) });
    } else img = await wc.capturePage();
    fs.mkdirSync(shotsDir, { recursive: true });
    fs.writeFileSync(path.join(shotsDir, `${name}.png`), img.toPNG());
    console.log(`shot ${name}`);
  };
  /** A paste as a person does it: the text goes to the system clipboard and Ctrl+V (Cmd+V on a Mac) goes to the page. */
  const paste = async (text) => {
    require("electron").clipboard.writeText(text);
    const modifiers = [process.platform === "darwin" ? "meta" : "control"];
    wc.focus();
    wc.sendInputEvent({ type: "keyDown", keyCode: "V", modifiers });
    wc.sendInputEvent({ type: "keyUp", keyCode: "V", modifiers });
    await wait(300);
  };
  /** A key, as the keyboard sends it. */
  const press = async (keyCode) => {
    wc.focus();
    wc.sendInputEvent({ type: "keyDown", keyCode });
    wc.sendInputEvent({ type: "char", keyCode });
    wc.sendInputEvent({ type: "keyUp", keyCode });
    await wait(200);
  };
  // below the window's minimum too, for the layouts that only show in a narrow viewport
  const resize = async (w, h) => { const [mw, mh] = win.getMinimumSize(); win.setMinimumSize(Math.min(mw, w), Math.min(mh, h)); win.setSize(w, h); await wait(400); };
  /** The pointer over an element's middle, as a mouse moves there (for :hover). */
  const hover = async (selector) => {
    const z = wc.getZoomFactor();
    const c = await js(`(() => { const b = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 }; })()`);
    wc.sendInputEvent({ type: "mouseMove", x: Math.round(c.x * z), y: Math.round(c.y * z) });
    await wait(200);
  };
  const zoom = async (f) => { wc.setZoomFactor(f); await wait(400); };
  const record = (dir) => {
    fs.mkdirSync(dir, { recursive: true });
    let on = true, n = 0, last = Date.now();
    const lines = [];
    const loop = (async () => {
      while (on) {
        const t0 = Date.now();
        // a capture can fail while the page is between paints; that frame is skipped
        const img = await wc.capturePage().catch(() => null);
        if (!img || img.isEmpty()) { await wait(100); continue; }
        const name = `f${String(n++).padStart(5, "0")}.jpg`;
        fs.writeFileSync(path.join(dir, name), img.toJPEG(90));
        const now = Date.now();
        if (lines.length) lines.push(`duration ${((now - last) / 1000).toFixed(3)}`);
        lines.push(`file '${name}'`);
        last = now;
        await wait(Math.max(0, 66 - (Date.now() - t0)));
      }
    })();
    return async () => {
      on = false;
      await loop;
      const lastFile = lines[lines.length - 1];
      lines.push("duration 0.066", lastFile);
      fs.writeFileSync(path.join(dir, "list.txt"), `${lines.join("\n")}\n`);
      console.log(`recorded ${n} frames`);
    };
  };
  let code = 0;
  try {
    await require(path.resolve(planFile))({ js, click, until, wait, shot, record, paste, press, resize, zoom, hover, frameJs });
  } catch (e) {
    console.log(`FAILED: ${e.message}`);
    await shot("failure").catch(() => {});
    code = 1;
  }
  app.once("quit", () => process.exit(code));
  app.quit();
});
