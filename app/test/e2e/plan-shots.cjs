// The app's screens beside the prototype's (shots/app-proto), on the stand-in engine with a real-looking model and two
// cards: new chat, conversation, tool steps, an edit waiting (the card docked above the composer), the edit applied, the Explorer,
// Git changes, Salty, the server menu, the mode and thinking pickers, Models (and a model's settings), Engine, Settings.
// Needs the same variables as plan-agent.cjs, on a box made with E2E_BOX_GPU=fake-gpu-two (two cards).
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

module.exports = async (h) => {
  const { js, click, until, wait, shot, hover, press } = h;
  const { data, work } = require("./fake-setup.cjs").prepare();
  // the catalog and the community runs the engine release ships, under the stand-in engine
  const docs = path.join(data, "engines", "v9.0.1", "docs");
  fs.mkdirSync(path.join(docs, "models"), { recursive: true });
  fs.copyFileSync(path.join(__dirname, "fake-engine-docs", "models.json"), path.join(docs, "models", "models.json"));
  fs.cpSync(path.join(__dirname, "../../../manager/src/testdata/runs"), path.join(docs, "community", "runs"), { recursive: true });
  const pack = path.join(data, "models", "Qwen4-35B-A3B-NVFP4.basalt");
  fs.writeFileSync(pack, "");
  fs.writeFileSync(path.join(data, "basalt_config.json"), JSON.stringify({ models: [{ alias: "qwen4", model: pack, "max-context": 131072, kv: "int8", gpu: "0,1" }] }, null, 2));
  const git = (...a) => execFileSync("git", a, { cwd: work });
  git("init", "-q", "-b", "main"); git("config", "user.name", "E2E"); git("config", "user.email", "e2e@example.com"); git("add", "-A"); git("commit", "-qm", "greet");
  const { ask, idle, lastAnswer } = require("./fake-setup.cjs").drivers({ js, click, until, wait }, work);
  const C = "#view .chatv";
  const nav = (p) => require("./onb.cjs").nav(h, p);

  await require("./onb.cjs").pairBox(h);
  await nav("chat");
  await until(`document.querySelector("${C} .pick [data-start]")`, "Start in the chat", 30000);
  await click(`${C} .pick [data-start]`);
  await until(`document.querySelector("#machine .hs.ready")`, "the engine ready", 90000);
  await wait(800);
  await shot("app-empty");
  await click(`${C} [data-mode]`); await wait(200); await shot("app-pop-mode"); await click(`${C} [data-mode]`);
  await click(`${C} [data-think]`); await wait(200); await shot("app-pop-thinking"); await click(`${C} [data-think]`);

  // a conversation, with a few requests for the Engine page's sparklines
  for (const q of ["What is a basalt column?", "[fast] tell me more", "[diff] show me"]) {
    await ask(C, q);
    await until(`${lastAnswer(C)}.length > 20 && !document.querySelector("${C} .send.stop")`, "the reply", 60000);
    await idle(C, "the reply to end");
  }
  await shot("app-chat");
  // the context ring: low as it is, its popover on hover, then amber past 80% of the point where old tool results are
  // shortened (the ring's fill is set by hand for that shot: the stand-in engine's usage stays small)
  await until(`document.querySelector("${C} .cnote .ring")`, "the context ring", 10000);
  if (!/^\d+%$/.test(await js(`document.querySelector("${C} .cnote").firstChild.nextSibling.textContent`))) throw new Error("the ring has no percentage");
  await shot("composer-ring-low", `${C} .box`, 16);
  await js(`document.querySelectorAll(".toast").forEach((t) => t.remove())`); // a stray toast may sit over the ring
  await hover("#chats"); await hover(`${C} .cnote .ring`);
  await wait(200);
  if (!(await js(`getComputedStyle(document.querySelector("${C} .cnote .cpop")).display !== "none" && document.querySelector("${C} .cnote .cpop b").textContent.includes(" tokens")`))) throw new Error("no popover on hover: " + await js(`JSON.stringify([document.querySelector("${C} .cnote").matches(":hover"), getComputedStyle(document.querySelector("${C} .cnote .cpop")).display, JSON.stringify(document.querySelector("${C} .cnote").getBoundingClientRect()), (() => { const b = document.querySelector("${C} .cnote").getBoundingClientRect(); return document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2)?.outerHTML.slice(0, 150); })()])`));
  await shot("composer-ring-hover", `${C} .box`, 90);
  await hover("#chats");
  // the composer redraws the ring as frames come; it is held still for this shot
  await js(`(() => { const n = document.querySelector("${C} .cnote"), r = n.querySelector(".ring"); r.classList.add("hot"); const f = r.querySelector(".fill"), c = 2 * Math.PI * 6; f.setAttribute("stroke-dasharray", (0.9 * c) + " " + c); n.childNodes[1].textContent = "90%"; Object.defineProperty(n, "innerHTML", { set() {} }); Object.defineProperty(n, "textContent", { set() {} }); })()`);
  await shot("composer-ring-high", `${C} .box`, 16);
  await hover("#chats");
  // the answer's action row up close, at 1x and as a 2x display draws it: every icon a clean 1.5 px stroke
  const row = `${C} .msg.a:last-of-type .acts`;
  await js(`document.querySelector("${row}").classList.add("show")`);
  await h.hover(`${C} .msg.a:last-of-type .acts [data-act=regen]`);
  await shot("icons-acts-1x", row, 16);
  await h.zoom(2); await h.hover(`${C} .msg.a:last-of-type .acts [data-act=regen]`); await shot("icons-acts-2x", row, 16); await h.zoom(1);
  await js(`document.querySelector("${row}").classList.remove("show")`);

  // a new chat in a folder: the picker with the recent folder, tool steps, an edit waiting, the edit applied
  await nav("chat");
  await until(`document.querySelector("${C} .pick .fold[data-pickf]")`, "the recent folder", 20000);
  await shot("folder-recent");
  await click(`${C} .pick .fold[data-pickf]`);
  await until(`document.querySelector("${C} .fold[aria-current=true]") && !document.querySelector("${C} textarea").disabled`, "the recent folder picked", 20000);
  await click('[data-p="files"]');
  await until(`document.querySelector("#p-files .trow")`, "the folder's files", 20000);
  await wait(300);
  await shot("app-p-files");
  await click('#tools [data-p="files"]');
  await ask(C, "[reads] look around");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the reads", 20000);
  await idle(C, "the reads to end");
  await shot("app-tools");
  // the Changes button with nothing changed: a square icon button, no count slot
  await h.hover('[data-p="changes"]');
  await shot("topbar-changes-0", "#tools", 10);
  await ask(C, "[edit] say hi");
  await until(`document.querySelector("${C} .dock [data-allow=once]")`, "the edit waiting", 20000);
  await wait(300);
  await shot("app-approve");
  await shot("grouping-pending");
  await click(`${C} .dock [data-allow=once]`);
  await until(`${lastAnswer(C)}.includes("All done.")`, "the edit applied", 20000);
  await idle(C, "the edit to end");
  await shot("app-done");
  // one fold per turn: live (the line says what it does now), collapsed, and opened with thoughts, steps and a note
  await ask(C, "[mix] look around");
  const mx = `[...document.querySelectorAll("${C} .msg.a")].pop()`;
  await until(`${mx}.querySelector(".ghead span")?.textContent === "Thinking" && ${mx}.querySelector(".ghead em")?.textContent === "5 steps"`, "the mixed turn thinking", 20000);
  await shot("grouping-live");
  await until(`${lastAnswer(C)}.includes("nothing else in the folder needs it")`, "the mixed turn's answer", 20000);
  await idle(C, "the mixed turn to end");
  await shot("grouping-collapsed");
  await js(`${mx}.querySelector(".ghead").click()`);
  for (let n = 0; n < 2; n++) await js(`${mx}.querySelector("[data-run][aria-expanded=false]")?.click()`);
  await js(`${mx}.querySelector(".grun [data-thought]").click()`);
  await until(`${mx}.querySelector(".grun .tthink")`, "a thought opened");
  await shot("grouping-opened");
  // the edit opened greet.txt in Files by itself; put it away and go back to the tree
  await until(`document.querySelector("#p-files.on .code")`, "the edited file open in Files");
  // a one-line file still gets a card from under the panel header to the bottom of the panel
  const fill = await js(`(() => { const r = (e) => e.getBoundingClientRect(), c = r(document.querySelector("#p-files .code")), p = r(document.querySelector("#p-files")), t = r(document.querySelector("#p-files .t")); return { code: c.height, room: p.bottom - t.bottom, bottom: p.bottom - c.bottom }; })()`);
  if (fill.code < fill.room - 30 || fill.bottom > 16) throw new Error(`the code card does not fill the panel: ${JSON.stringify(fill)}`);
  await shot("files-one-line");
  await click("#p-files [data-fback]");
  await click('#tools [data-p="files"]');
  // two more changed files: the button fits the icon and the count, evenly padded
  fs.writeFileSync(path.join(work, "notes.txt"), "a note\n");
  fs.writeFileSync(path.join(work, "todo.txt"), "a todo\n");
  await click('[data-p="changes"]');
  await until(`document.querySelector('[data-p="changes"] .cnum')?.textContent === "3"`, "three changes counted", 20000);
  await click('[data-p="changes"]');
  await h.hover('[data-p="changes"]');
  await shot("topbar-changes-3", "#tools", 10);
  await click('[data-p="changes"]');
  await until(`document.querySelector("#p-changes [data-cf]")`, "the changed file", 20000);
  await click("#p-changes [data-cf]");
  await until(`document.querySelector("#p-changes .diff .a")`, "the diff");
  await until(`document.querySelector("#p-changes [data-msg]")?.value.length > 0`, "the commit message", 20000);
  await shot("app-p-changes");

  // the Files panel's image viewer: a photo-like PNG, a transparent PNG over the checkerboard, and an SVG the model
  // writes, opened from its step, shown as a picture (its script never runs) and as code
  const png = (w, hgt, px) => {
    const zlib = require("node:zlib");
    const chunk = (type, data) => { const b = Buffer.alloc(8 + data.length + 4); b.writeUInt32BE(data.length, 0); b.write(type, 4); data.copy(b, 8); b.writeUInt32BE(zlib.crc32(Buffer.concat([Buffer.from(type), data])) >>> 0, 8 + data.length); return b; };
    const raw = Buffer.alloc((w * 4 + 1) * hgt);
    for (let y = 0; y < hgt; y++) for (let x = 0; x < w; x++) Buffer.from(px(x, y)).copy(raw, y * (w * 4 + 1) + 1 + x * 4);
    const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(hgt, 4); ihdr[8] = 8; ihdr[9] = 6;
    return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ihdr), chunk("IDAT", zlib.deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
  };
  fs.writeFileSync(path.join(work, "sunset.png"), png(320, 200, (x, y) => [255 - y, 90 + (x >> 2), 40 + (y >> 1), 255]));
  fs.writeFileSync(path.join(work, "badge.png"), png(160, 160, (x, y) => { const d = Math.hypot(x - 80, y - 80); return d < 60 ? [255, 122, 61, 255] : d < 70 ? [255, 181, 71, 140] : [0, 0, 0, 0]; }));
  fs.writeFileSync(path.join(work, "long.txt"), `short first line\n${"a very long line without a break that goes on and on ".repeat(60)}\nthird line\nfourth line\n`);
  fs.mkdirSync(path.join(work, "site", "img"), { recursive: true });
  fs.writeFileSync(path.join(work, "site", "style.css"), "body{margin:0;font:15px system-ui;background:#f6f1ea;color:#2a2622}header{background:#1c1d20 url(img/stripe.png) repeat-x bottom;color:#fff;padding:28px 32px}h1{margin:0;font-size:26px}main{padding:24px 32px}.card{background:#fff;border-radius:10px;padding:18px;display:flex;gap:18px;align-items:center;box-shadow:0 1px 3px rgba(0,0,0,.08)}");
  fs.writeFileSync(path.join(work, "site", "img", "stripe.png"), png(8, 6, () => [255, 122, 61, 255]));
  fs.writeFileSync(path.join(work, "site", "img", "badge.png"), fs.readFileSync(path.join(work, "badge.png")));
  fs.writeFileSync(path.join(work, "site", "index.html"), '<!DOCTYPE html><html><head><link rel="stylesheet" href="style.css"><link rel="stylesheet" href="https://example.com/x.css"></head><body><header><h1>Basalt Desktop</h1></header><main><div class="card"><img src="img/badge.png" width="96" height="96" alt="badge"><div><b>Local models, one click.</b><p>A stylesheet and an image beside the page, inlined from the folder.</p></div></div><img src="../../outside.png" alt=""></main></body></html>');
  await click('[data-p="files"]');
  await until(`document.querySelector('#p-files [data-file="sunset.png"]')`, "the PNGs in the tree", 20000);
  await click('#p-files [data-file="sunset.png"]');
  await until(`document.querySelector("#p-files .imeta")?.textContent.startsWith("320 × 200 px")`, "the PNG with its size", 10000);
  await shot("files-png");
  // the picture sits in the middle of the panel, both ways, with the size line just under it
  const mid = await js(`(() => { const p = document.querySelector("#p-files .pbody").getBoundingClientRect(), i = document.querySelector("#p-files .imgbox").getBoundingClientRect(), m = document.querySelector("#p-files .imeta").getBoundingClientRect();
    return { dx: Math.abs((i.left + i.right) / 2 - (p.left + p.right) / 2), dy: Math.abs((i.top + m.bottom) / 2 - (p.top + 20 + p.bottom) / 2), gap: m.top - i.bottom }; })()`);
  if (mid.dx > 3 || mid.dy > 60 || mid.gap > 16) throw new Error(`the picture is not centred: ${JSON.stringify(mid)}`);
  await click("#p-files [data-fback]");
  // a text file with one very long line: the numbers in their own column, one per line, the code column wide, the
  // long line wrapped (Salty shares the one right panel, so it is never open beside the file)
  await click('#p-files [data-file="long.txt"]');
  await until(`document.querySelector("#p-files .code.wrap")`, "the long-line file", 10000);
  const lines = () => js(`(() => { const d = [...document.querySelectorAll("#p-files .code.wrap > div")]; const r = (e) => e.getBoundingClientRect();
    return { code: r(d[0].querySelector("span")).width, n1: r(d[0].querySelector("i")).top, n2: r(d[1].querySelector("i")).top, n3: r(d[2].querySelector("i")).top, l2: r(d[1]).top, l2h: r(d[1]).height, l3: r(d[2]).top, path: document.querySelector("#p-files .fpath")?.textContent }; })()`);
  const checkLines = (o, when) => {
    if (o.code < 200 || !(o.n2 > o.n1) || !(o.n3 > o.n2) || Math.abs(o.n2 - o.l2) > 14 || o.l2h < 60) throw new Error(`the code view ${when}: ${JSON.stringify(o)}`);
  };
  const l = await lines();
  checkLines(l, "at the default width");
  if (!/ \/ long\.txt$/.test(l.path)) throw new Error(`the path line: ${l.path}`);
  await shot("files-long-line");
  if (await js(`!document.querySelector("#p-files [data-fcopy]") || !document.querySelector("#p-files [data-fsave]")`)) throw new Error("the viewer has no copy or save");
  await click("#p-files [data-fback]");
  await click('#p-files [data-file="badge.png"]');
  await until(`document.querySelector("#p-files .imeta")?.textContent.startsWith("160 × 160 px")`, "the transparent PNG", 10000);
  await shot("files-png-transparent");
  await click('#tools [data-p="files"]');
  await ask(C, "[img] draw a logo");
  await until(`document.querySelector("${C} .dock [data-allow=once]")`, "the SVG write waiting", 20000);
  await click(`${C} .dock [data-allow=once]`);
  await idle(C, "the image turn to end");
  // the step is in the finished turn's fold
  await js(`(() => { const m = [...document.querySelectorAll("${C} .msg.a")].pop(); if (!m.querySelector(".steps.open")) m.querySelector(".ghead").click(); })()`);
  await until(`document.querySelector('${C} [data-img="logo.svg"]')`, "the image step", 20000);
  await click(`${C} [data-img="logo.svg"]`);
  await until(`document.querySelector("#p-files.on .imgv img")?.naturalWidth > 0`, "the SVG as a picture", 10000);
  if (await js(`document.title === "ran"`)) throw new Error("the SVG's script ran");
  await shot("files-svg-image");
  await click("#p-files [data-fsvg]");
  await until(`document.querySelector("#p-files .code.wrap")`, "the SVG as code", 10000);
  await shot("files-svg-code");
  await click('#tools [data-p="files"]');

  // the HTML preview: a page the model writes, opened from its step, runs its script but cannot reach the network;
  // a page beside its stylesheet and image shows them inlined, and a URL it names stays blocked
  await ask(C, "[html] make a page");
  await until(`document.querySelector("${C} .dock [data-allow=once]")`, "the page write waiting", 20000);
  await click(`${C} .dock [data-allow=once]`);
  await idle(C, "the page turn to end");
  // the step is in the finished turn's fold
  await js(`(() => { const m = [...document.querySelectorAll("${C} .msg.a")].pop(); if (!m.querySelector(".steps.open")) m.querySelector(".ghead").click(); })()`);
  await until(`document.querySelector('${C} [data-img="page.html"]')`, "the page step", 20000);
  await click(`${C} [data-img="page.html"]`);
  await until(`document.querySelector("#p-files.on iframe.htmlv")`, "the preview", 10000);
  for (let i = 0; i < 50 && (await h.frameJs("document.title")) !== "blocked"; i++) await wait(100);
  const ran = await h.frameJs(`[document.getElementById("js").textContent, document.title]`);
  if (!ran || ran[0] !== "Scripts run in the preview." || ran[1] !== "blocked") throw new Error(`the preview's script and network: ${JSON.stringify(ran)}`);
  await shot("files-html-simple");
  await click("#p-files [data-fback]");
  await until(`document.querySelector('#p-files [data-dir="site"]')`, "the site folder", 10000);
  await click('#p-files [data-dir="site"]');
  await until(`document.querySelector('#p-files [data-file="site/index.html"]')`, "the site page", 10000);
  await click('#p-files [data-file="site/index.html"]');
  await until(`document.querySelector("#p-files.on iframe.htmlv")`, "the site preview", 10000);
  await wait(500);
  const styled = await h.frameJs(`[getComputedStyle(document.body).backgroundColor, document.querySelector(".card img").naturalWidth, getComputedStyle(document.querySelector("header")).backgroundImage.slice(0, 16)]`);
  if (!styled || styled[0] !== "rgb(246, 241, 234)" || styled[1] !== 160 || styled[2] !== 'url("data:image/') throw new Error(`the site's assets inlined: ${JSON.stringify(styled)}`);
  await shot("files-html-assets");
  await click("#p-files [data-fsvg]");
  await until(`document.querySelector("#p-files .code.wrap")`, "the page as code", 10000);
  await click("#p-files [data-fsvg]");
  await until(`document.querySelector("#p-files iframe.htmlv") && document.querySelector("#p-files [data-freload]")`, "the preview again with Reload", 10000);
  await click('#tools [data-p="files"]');
  await click('[data-p="salty"]');
  await until(`document.querySelector("#drawer.on .sconv textarea")`, "Salty's panel");
  await wait(300);
  await shot("app-p-salty");
  await click('[data-p="salty"]');

  await click("#machine");
  await until(`document.querySelector("#mmenu:not([hidden])")`, "the server menu");
  await shot("app-menu");
  await click("#machine");

  for (const v of ["models", "engine", "settings"]) {
    await nav(v);
    await wait(1500);
    await shot(`app-v-${v}`);
    if (v === "engine") {
      // the rest of the page: slots, the doctor's checks and every card of the box's hardware
      await until(`document.querySelector(".list.hw .hrow")`, "the hardware rows", 20000);
      await js(`document.querySelector("#view .scroll").scrollTop = 1e6`); await wait(300);
      await shot("app-v-engine-end");
    }
  }
  // Settings: the support section at the foot, the config checks with OK and with an error, the sidebar footer
  await nav("settings");
  await until(`document.querySelector(".supportcard .support-link")`, "the support section", 20000);
  const sup = await js(`(() => { const l = [...document.querySelectorAll(".support-link")].map((e) => Math.round(e.getBoundingClientRect().width)); return { n: l.length, w: l, hrefs: [...document.querySelectorAll(".support-link")].map((e) => e.href), alt: document.querySelector(".support-alt a")?.href }; })()`);
  if (sup.n !== 3 || Math.max(...sup.w) - Math.min(...sup.w) > 1 || !sup.hrefs[0].endsWith("/sponsors/jesdga95") || sup.alt !== "https://github.com/jesdga95/basalt/blob/main/docs/community.md") throw new Error(`the support section: ${JSON.stringify(sup)}`);
  await shot("settings-support", ".s-support", 40);
  await until(`document.querySelector(".checks .chk .hs.ready")`, "the config checks", 20000);
  await shot("settings-checks-ok", ".cfgbar", 40);
  await js(`(() => { const t = document.querySelector(".code textarea"); window.__cfg = t.value; t.value = t.value.replace(/\}\s*$/, ""); t.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await until(`document.querySelector(".checks .chk.bad .hs.offline")`, "the config error", 20000);
  await shot("settings-checks-error", ".cfgbar", 40);
  await shot("sidebar-footer", "#machine", 40);
  await js(`(() => { const t = document.querySelector(".code textarea"); t.value = window.__cfg; t.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await nav("models");
  await until(`document.querySelector("[data-msettings]")`, "a model's settings cog", 20000);
  await click("[data-msettings]");
  await until(`document.querySelector(".dlg input[name=ctx]")`, "the model's settings");
  // KV from the engine with Default first, the cards with All (one always stays on), the context with quick values
  // up to the model's most, checked as it is typed
  const kv = await js(`[...document.querySelectorAll(".dlg [name=kv] ~ *, .dlg .seg:not(.multi) button")].map((b) => b.textContent)`);
  if (kv.join("|") !== "Default (fp16)|fp16|int8|nvfp4") throw new Error(`the KV choices: ${kv}`);
  // the experimental note shows under the control only while that format is picked
  const note = () => js(`(() => { const n = document.querySelector(".dlg [data-note]"); return n && !n.hidden ? n.textContent : ""; })()`);
  if (await note()) throw new Error("the experimental note shows with int8 picked");
  await click('.dlg .seg:not(.multi) [data-opt="nvfp4"]');
  if ((await note()) !== "Experimental") throw new Error("no experimental note for nvfp4");
  await shot("model-settings-kv-experimental", ".dlg", 16);
  await click('.dlg .seg:not(.multi) [data-opt="int8"]');
  await until(`document.querySelector('.dlg .seg.multi [data-opt="all"]')?.getAttribute("aria-pressed") === "true"`, "the cards, all on", 5000);
  await click('.dlg .seg.multi [data-opt="1"]');
  await click('.dlg .seg.multi [data-opt="1"]');
  if ((await js(`document.querySelector(".dlg input[name=gpu]").value`)) !== "1") throw new Error("the last card on turned off");
  await click('.dlg .seg.multi [data-opt="0"]');
  await js(`(() => { const i = document.querySelector(".dlg input[name=ctx]"); i.value = "99999999"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await until(`!document.querySelector(".dlg .dlg-err").hidden && document.querySelector(".dlg [data-dyes]").disabled`, "too long a context refused in the modal", 5000);
  await shot("model-settings-invalid", ".dlg", 16);
  await click(".dlg [data-quick]:last-of-type");
  await until(`document.querySelector(".dlg .dlg-err").hidden && !document.querySelector(".dlg [data-dyes]").disabled`, "the most, accepted", 5000);
  await shot("app-model-settings");
  await shot("model-settings", ".dlg", 16);
  await click(".dlg [data-dno]");

  // the loaded row: its live speed, the benchmark and the cog, no "Loaded"; a paused download: Resume and Cancel
  const models = path.join(data, "models"), part = path.join(models, "Qwen3.8-Flash-Next-NVFP4.basalt");
  fs.writeFileSync(`${part}.part`, Buffer.alloc(1 << 20));
  fs.writeFileSync(`${part}.part.ranges`, `20000000000\n0 7400000000 20000000000\n`);
  await nav("engine"); await nav("models");
  await until(`document.querySelector("[data-cancel]")`, "the paused download", 20000);
  if (await js(`document.querySelector(".mrow.cur").textContent.includes("Loaded")`)) throw new Error("the loaded row still says Loaded");
  await js(`document.querySelector("#view .scroll").scrollTop = 0`);
  await shot("models-rows");
  // Cancel asks in the dialog first; keeping it leaves the partial file
  await click("[data-cancel]");
  await until(`document.querySelector(".dlg [data-dyes]")?.textContent === "Cancel the download"`, "the cancel question");
  await shot("models-cancel");
  await click(".dlg [data-dno]");
  if (!fs.existsSync(`${part}.part`)) throw new Error("keeping the download deleted it");
  // the benchmark: four fixtures against the engine through the Manager, then the dashboard's card
  await js(`document.querySelector("[data-bench]").focus()`); // a real click focuses the button; the card gives focus back to it
  await click("[data-bench]");
  await until(`document.querySelector(".dlg [data-dyes]")?.textContent === "Run it"`, "the benchmark question");
  await click(".dlg [data-dyes]");
  await until(`document.querySelector(".bench .br")`, "the benchmark running");
  await wait(500);
  await shot("bench-running");
  await until(`document.querySelector(".bench canvas")`, "the benchmark card", 60000);
  await wait(800);
  await shot("bench-card");
  await click(".bench [data-bstyle]"); await wait(800);
  await shot("bench-card-salty");
  await click(".bench [data-bcopy]");
  await until(`document.querySelector(".bench [data-bcopy]")?.textContent === "Copied"`, "the Copy image button's Copied state");
  if (await js(`document.querySelector(".bench .note").textContent`)) throw new Error("a note shows under the card after a good copy");
  await shot("bench-card-copied");
  await until(`document.querySelector(".bench [data-bcopy]")?.textContent === "Copy image"`, "the Copy image button back after 1.5 s", 3000);
  await h.resize(900, 800); await wait(400);
  await shot("bench-card-900");
  await h.resize(1440, 900); await wait(300);
  await press("Escape");
  await until(`!document.querySelector(".bench")`, "Escape closing the card");
  await until(`document.activeElement?.matches("[data-bench]")`, "focus back on the benchmark button");

  // every server page fits its column with Salty's panel open, down to a 1000 px window: no sideways scroll, nothing
  // past the column's right edge
  await click('[data-p="salty"]');
  await until(`document.querySelector("#drawer.on")`, "Salty's panel");
  for (const w of [1000, 1280, 1440]) {
    await h.resize(w, 800);
    for (const v of ["engine", "models", "settings"]) {
      await nav(v);
      await wait(1200);
      const over = await js(`(() => { const s = document.querySelector("#view > *"); const r = s.getBoundingClientRect();
        const edge = r.left + s.clientWidth;
        const wide = [...s.querySelectorAll("*")].filter((e) => e.getClientRects().length && e.getBoundingClientRect().right > edge + 1 && !e.parentElement.closest(".logbox, .term, .diff, pre")).slice(0, 3).map((e) => e.tagName + "." + e.className);
        return { sideways: s.scrollWidth - s.clientWidth, main: Math.round(r.width), wide }; })()`);
      if (over.sideways > 1 || over.wide.length) throw new Error(`${v} at ${w} px overflows: ${JSON.stringify(over)}`);
      await shot(`narrow-${v}-${w}`);
    }
  }
  await h.resize(1440, 900);
  await click('[data-p="salty"]');
};
