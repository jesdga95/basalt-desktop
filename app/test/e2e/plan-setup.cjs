// The smoke without a model: pair this PC's Manager, then every page as it looks before the engine runs.
module.exports = async ({ js, click, until, shot }) => {
  await until(`document.querySelector(".machines, .first, .engine, .chat")`, "the first page");
  if (await js(`!!document.querySelector("[data-local]")`)) {
    await shot("01-machines-unpaired");
    await click("[data-local]");
  }
  await until(`!document.querySelector(".machines")`, "pairing this PC", 40000);
  await until(`document.querySelector(".first .cc pre") && !document.querySelector(".first .cc pre").textContent.includes("Finding")`, "the recommended config", 40000).catch(() => {});
  if (await js(`!!document.querySelector(".first")`)) { await shot("02-first-run"); await click("[data-models]"); }
  for (const [page, sel, name] of [["models", ".models .mrow", "03-models"], ["engine", ".engine .heroes", "04-engine-stopped"], ["machines", ".machines", "05-machines"]]) {
    await js(`document.querySelector('[data-go="${page}"]') ? document.querySelector('[data-go="${page}"]').click() : null`);
    await until(`document.querySelector("${sel}")`, page);
    await shot(name);
  }
  await click("[data-dots]");
  await click('#pop [data-go="settings"]');
  await until(`document.querySelector(".settings textarea, .settings .cc pre")`, "settings");
  await shot("06-settings");
  await click("[data-salty]");
  await js(`(() => { const t = document.querySelector("#drawer textarea"); t.value = "kv cache int8"; t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await until(`document.querySelector("#drawer .book .hit")`, "Salty's book answer", 20000);
  await shot("07-salty-book-mode");
  await click("#drawer .hit [data-doc]");
  await until(`document.querySelectorAll("#drawer .cm.a").length > 1`, "the opened docs section", 20000);
  await shot("08-salty-doc-open");
};
