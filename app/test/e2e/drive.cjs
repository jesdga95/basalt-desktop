// Drives the built app headless for the end-to-end smoke: `electron test/e2e/drive.cjs <plan.cjs> <shots dir>`.
// The plan exports an async function that gets { js, click, until, wait, shot } and walks the app like a person would.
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
  /** Waits until `code` is truthy in the page, at most `ms`; throws with `what` on timeout. */
  const until = async (code, what, ms = 30000) => {
    const end = Date.now() + ms;
    while (Date.now() < end) { if (await js(`!!(${code})`).catch(() => false)) return; await wait(250); }
    throw new Error(`timed out waiting for ${what}`);
  };
  const click = (selector) => js(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) throw new Error("no ${selector.replace(/"/g, "'")}"); el.click(); return true; })()`);
  const shot = async (name) => {
    await wait(400);
    const img = await wc.capturePage();
    fs.mkdirSync(shotsDir, { recursive: true });
    fs.writeFileSync(path.join(shotsDir, `${name}.png`), img.toPNG());
    console.log(`shot ${name}`);
  };
  let code = 0;
  try {
    await require(path.resolve(planFile))({ js, click, until, wait, shot });
  } catch (e) {
    console.log(`FAILED: ${e.message}`);
    await shot("failure").catch(() => {});
    code = 1;
  }
  app.once("quit", () => process.exit(code));
  app.quit();
});
