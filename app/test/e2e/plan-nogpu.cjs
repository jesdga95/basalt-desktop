// The smoke on a machine without a GPU (CI runners): pair this PC's Manager, see the missing GPU named on the first
// run page, and every page render without an engine.
module.exports = async ({ js, click, until, shot }) => {
  await until(`document.querySelector("[data-local]")`, "the machines page with Use this PC");
  await shot("01-machines-unpaired");
  await click("[data-local]");
  await until(`document.querySelector(".first h2")`, "the first run page after pairing", 60000);
  await until(`document.querySelector(".first h2").textContent.includes("No NVIDIA GPU")`, "the missing GPU named", 20000);
  await shot("02-first-run-no-gpu");
  await click(".first [data-models]");
  await until(`document.querySelector(".models")`, "models");
  await shot("03-models");
  for (const [page, sel, name] of [["engine", ".engine .heroes", "04-engine"], ["machines", ".machines", "05-machines"], ["settings", ".settings textarea, .settings .cc pre", "06-settings"]]) {
    await click("[data-dots]");
    await click(`#pop [data-go="${page}"]`);
    await until(`document.querySelector("${sel}")`, page);
    await shot(name);
  }
};
