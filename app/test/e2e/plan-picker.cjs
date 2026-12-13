// The file picker against a stand-in Manager (test/e2e/box.sh, with its models folder): Settings, Models folder,
// Change picks another folder in folder mode and saves it; Models, Add a model file picks a pack outside the models
// folder in file mode, which becomes a config entry and a row; picking it again only shows that row. On the way, the
// states: a models folder with packs, the filter, an empty folder, a folder it may not open, and a narrow window.
// Needs E2E_BOX_PORT and E2E_BOX_CODE (box.sh), E2E_MANAGER_DATA (the box's data folder) and E2E_PICKER_DIR, an empty
// folder the plan fills with the files.
const fs = require("node:fs");
const path = require("node:path");

/** A pack with only its header and meta section, the model's name in the meta, padded (sparse) to `bytes`. */
function pack(file, name, bytes) {
  const head = Buffer.alloc(64 << 10);
  head.write("BASALTMF", 0, "latin1");
  head.writeUInt32LE(2, 8);
  head.writeUInt32LE(1, 12);
  const meta = Buffer.from(JSON.stringify({ format: "basalt", version: 2, name, tensors: {} }));
  head.write("meta", 64, "latin1");
  head.writeBigUInt64LE(BigInt(64 << 10), 64 + 64);
  head.writeBigUInt64LE(BigInt(meta.length), 64 + 72);
  fs.writeFileSync(file, Buffer.concat([head, meta]));
  fs.truncateSync(file, bytes);
}

module.exports = async (h) => {
  const { js, click, until, wait, resize } = h;
  // a toast from an earlier page would sit over the picker in the shots
  const shot = async (name) => { await js(`document.querySelector("#toast").innerHTML = ""`); await h.shot(name); };
  const root = process.env.E2E_PICKER_DIR;
  if (!root || !process.env.E2E_MANAGER_DATA) throw new Error("set E2E_PICKER_DIR and E2E_MANAGER_DATA");
  const lib = path.join(root, "library"), keep = path.join(root, "keep"), empty = path.join(root, "empty"), locked = path.join(root, "locked");
  for (const d of [lib, path.join(lib, "old-gguf"), keep, empty, locked]) fs.mkdirSync(d, { recursive: true });
  pack(path.join(lib, "Qwen3.8-Flash-Next-NVFP4.basalt"), "Qwen3.8 Flash-Next", 48.9e9);
  pack(path.join(lib, "Gemma-4-26B-A4B-it-NVFP4-F8.basalt"), "Gemma 4 26B A4B", 16.0e9);
  pack(path.join(lib, "Basalt-Merge-12B.basalt"), "Basalt Merge 12B", 7.3e9);
  fs.writeFileSync(path.join(lib, "old-gguf", "Qwen3.6-35B-A3B-Q4_K_M.gguf"), "");
  fs.writeFileSync(path.join(lib, "notes.txt"), "x".repeat(2048));
  fs.writeFileSync(path.join(lib, ".hidden"), "");
  fs.chmodSync(locked, 0o000);
  const nav = (p) => require("./onb.cjs").nav(h, p);
  const P = ".dlg-back .fp";
  const rows = () => js(`[...document.querySelectorAll("${P} .fr")].map((r) => r.textContent)`);
  const go = async (dir, what) => {
    await js(`(() => { const b = document.createElement("button"); b.dataset.go = ${JSON.stringify(dir)}; b.hidden = true; document.querySelector("${P} .fp-list").appendChild(b); b.click(); })()`);
    await until(`document.querySelector("${P} .crumbs button:last-child")?.textContent === ${JSON.stringify(path.basename(dir))}`, what, 10000);
    await wait(150);
  };
  const filter = (q) => js(`(() => { const i = document.querySelector("${P} .fp-find input"); i.value = ${JSON.stringify(q)}; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);

  try {
    await require("./onb.cjs").pairBox(h);

    // Settings: Models folder, Change, in folder mode on the server
    await nav("settings");
    await until(`document.querySelector("#view [data-dir]")`, "Change on the models folder");
    await click("#view [data-dir]");
    await until(`document.querySelector("${P} .fp-side [data-go]") && document.querySelector("${P} .fp-f .sel span")`, "the picker in folder mode");
    if ((await js(`document.querySelector("${P} h3").textContent`)) !== "Models folder") throw new Error("not the folder picker");
    if ((await js(`document.querySelector("${P} .where").textContent`)) !== "On server") throw new Error("the picker does not say it is on the server");
    await go(root, "the picker's test folder");
    await until(`!document.querySelector("${P} [data-ok]").disabled`, "Use this folder ready");
    await shot("02-folder-mode");
    await go(keep, "the folder to keep models in");
    await until(`!document.querySelector("${P} [data-ok]").disabled`, "Use this folder ready");
    if (!(await js(`document.querySelector("${P} .fp-f .sel .p").title === ${JSON.stringify(keep)}`))) throw new Error("the footer does not name the folder");
    await go(empty, "the empty folder");
    if (!(await js(`document.querySelector("${P} .fp-empty")?.textContent === "This folder is empty."`))) throw new Error("no empty line");
    await go(locked, "the locked folder");
    await until(`document.querySelector("${P} .fp-note")?.textContent.includes("permission")`, "permission denied", 10000);
    if (!(await js(`document.querySelector("${P} [data-ok]").disabled`))) throw new Error("a folder that cannot be opened can be used");
    await shot("05-permission-denied");
    await go(keep, "back to the folder to keep");
    await click(`${P} [data-ok]`);
    await until(`!document.querySelector("${P}")`, "the picker closed");
    await until(`document.querySelector("#view .mrow code")?.title === ${JSON.stringify(keep)}`, "the models folder saved", 10000);

    // Models: Add a model file, in file mode, .basalt only
    await nav("models");
    await until(`document.querySelector("#view [data-addfile]") && document.querySelector("#view .mrow")`, "Add a model file");
    await click("#view [data-addfile]");
    await until(`document.querySelector("${P} .fr")`, "the picker in file mode");
    await go(lib, "the library folder");
    const names = await rows();
    if (names.length !== 5 || !names[0].startsWith("old-gguf") || names.some((n) => n.includes(".hidden"))) throw new Error(`rows: ${JSON.stringify(names)}`);
    if (!names.some((n) => n.startsWith("Basalt Merge 12B") && n.includes("Basalt-Merge-12B.basalt") && n.includes("7.3 GB"))) throw new Error(`no model name: ${JSON.stringify(names)}`);
    if (!(await js(`[...document.querySelectorAll("${P} .fr")].find((r) => r.textContent.startsWith("notes.txt")).disabled`))) throw new Error("a text file can be picked");
    if (!(await js(`document.querySelector("${P} [data-ok]").disabled`))) throw new Error("Add model is enabled with nothing picked");
    // a folder opens on a click, and up one folder comes back
    await js(`[...document.querySelectorAll("${P} .fr")].find((r) => r.textContent.startsWith("old-gguf")).click()`);
    await until(`document.querySelector("${P} .crumbs button:last-child")?.textContent === "old-gguf"`, "the subfolder");
    await click(`${P} [data-up]`);
    await until(`document.querySelector("${P} .crumbs button:last-child")?.textContent === "library"`, "up one folder");
    await js(`[...document.querySelectorAll("${P} .fr")].find((r) => r.textContent.startsWith("Basalt Merge")).click()`);
    await until(`!document.querySelector("${P} [data-ok]").disabled`, "Add model ready");
    await shot("01-file-mode");
    await filter("gemma");
    await until(`document.querySelectorAll("${P} .fr").length === 1`, "the filter");
    await shot("03-filter");
    await filter("zzz");
    await until(`document.querySelector("${P} .fp-empty")?.textContent === "Nothing here matches."`, "no match");
    await filter("");
    await go(empty, "the empty folder");
    if (!(await js(`document.querySelector("${P} .fp-empty")?.textContent === "No model files in this folder."`))) throw new Error("no empty line in file mode");
    await shot("04-empty-folder");
    await go(lib, "the library again");
    await resize(600, 800);
    await shot("06-narrow");
    if (await js(`getComputedStyle(document.querySelector("${P} .fp-side")).display !== "none"`)) throw new Error("the shortcuts show at 600 px");
    await resize(1440, 900);
    // a double click on a pack adds it
    await js(`(() => { const r = [...document.querySelectorAll("${P} .fr")].find((x) => x.textContent.startsWith("Basalt Merge")); r.click(); r.dispatchEvent(new MouseEvent("dblclick", { bubbles: true })); })()`);
    await until(`!document.querySelector("${P}")`, "the picker closed on the double click");
    await until(`document.querySelector('#view [data-pack$="Basalt-Merge-12B.basalt"]')`, "the added pack's row", 15000);
    const data = process.env.E2E_MANAGER_DATA;
    const cfg = () => JSON.parse(fs.readFileSync(path.join(data, "basalt_config.json"), "utf8"));
    const entries = cfg().models.filter((m) => m.model === path.join(lib, "Basalt-Merge-12B.basalt"));
    if (entries.length !== 1 || entries[0].alias !== "basalt-merge-12b") throw new Error(`config: ${JSON.stringify(cfg())}`);
    await shot("07-added");
    // the same pack again: nothing is added, its row is shown
    await click("#view [data-addfile]");
    await until(`document.querySelector("${P} .fr")`, "the picker again");
    await go(lib, "the library");
    await js(`[...document.querySelectorAll("${P} .fr")].find((r) => r.textContent.startsWith("Basalt Merge")).click()`);
    await click(`${P} [data-ok]`);
    await until(`!document.querySelector("${P}")`, "the picker closed");
    await wait(500);
    if (cfg().models.filter((m) => m.model === path.join(lib, "Basalt-Merge-12B.basalt")).length !== 1) throw new Error("the pack was added twice");
    // Escape closes it
    await click("#view [data-addfile]");
    await until(`document.querySelector("${P}")`, "the picker");
    await h.press("Escape");
    await until(`!document.querySelector("${P}")`, "the picker closed on Escape");
  } finally {
    fs.chmodSync(locked, 0o755);
  }
};
