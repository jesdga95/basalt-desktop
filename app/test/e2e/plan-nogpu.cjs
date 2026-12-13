// The smoke on a machine without a GPU (CI runners): the app does not start a Manager by itself, so the machines page
// comes first; pair this PC's Manager, see the missing GPU named with its way out on the first run page, and every
// page render without an engine.
module.exports = async ({ js, click, until, shot }) => {
  await until(`document.querySelector("[data-local]")`, "the machines page with Use this PC");
  await shot("01-machines-unpaired");
  await click("[data-local]");
  await until(`document.querySelector(".first .obfix h2")`, "the first run page after pairing", 60000);
  await until(`document.querySelector(".first .obfix h2").textContent.includes("no NVIDIA GPU")`, "the missing GPU named", 20000);
  await until(`!!document.querySelector('.first .obfix [data-go="machines"]')`, "the way to another machine", 5000);
  await shot("02-first-run-no-gpu");
  for (const [page, sel, name] of [["engine", ".engine .heroes", "04-engine"], ["machines", ".machines", "05-machines"], ["settings", ".settings textarea, .settings .cc pre", "06-settings"]]) {
    await click("[data-dots]");
    await click(`#pop [data-go="${page}"]`);
    await until(`document.querySelector("${sel}")`, page);
    await shot(name);
  }
  // the first run page has no top navigation; every other page does
  await click('#nav [data-go="models"]');
  await until(`document.querySelector(".models")`, "models");
  await shot("03-models");
};
