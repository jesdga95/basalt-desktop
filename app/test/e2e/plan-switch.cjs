// Engine versions without a GPU: two fake builds that answer --version and one that fails it. Switch to a good one,
// see a broken one roll back with its reason, and go back with Previous version. E2E_MANAGER_DATA is the Manager's
// data folder (the fakes are written into its engines folder). Linux and macOS only: the fakes are shell scripts.
const fs = require("node:fs");
const path = require("node:path");

function fake(data, tag, ok) {
  const bin = path.join(data, "engines", tag, "bin", "basalt");
  fs.mkdirSync(path.dirname(bin), { recursive: true });
  fs.writeFileSync(bin, ok ? `#!/bin/sh\necho ${tag}\n` : "#!/bin/sh\necho 'libcudart.so.13: cannot open shared object file' >&2\nexit 127\n", { mode: 0o755 });
}

module.exports = async ({ js, click, until, wait, shot }) => {
  const data = process.env.E2E_MANAGER_DATA;
  if (!data) throw new Error("set E2E_MANAGER_DATA");
  for (const [tag, ok] of [["v9.0.1", true], ["v9.0.2", false], ["v9.0.3", true]]) fake(data, tag, ok);
  fs.writeFileSync(path.join(data, "engines", "active"), "v9.0.1");
  await until(`document.querySelector("[data-local], #mdl .stx")`, "the app", 60000);
  if (await js(`!document.querySelector("#mdl .stx")`)) await click("[data-local]");
  await until(`document.querySelector("#mdl .stx")`, "this PC paired", 60000);
  // the first run page may redraw under the menu while it reads the machine, so open it until the page shows
  await until(`(() => { if (document.querySelector('.engine [data-tab="versions"]')) return true; document.querySelector("[data-dots]").click(); document.querySelector('#pop [data-go="engine"]')?.click(); return false; })()`, "the engine page", 30000);
  await click('.engine [data-tab="versions"]');
  const row = (tag) => `[...document.querySelectorAll(".engine .vrow")].find((r) => r.querySelector(".nm").textContent === "Basalt ${tag}")`;
  await until(`${row("v9.0.3")}?.querySelector("[data-switch]")`, "v9.0.3 with Switch to this version", 30000);
  await shot("switch-01-versions");

  await js(`${row("v9.0.3")}.querySelector("[data-switch]").click()`);
  await until(`document.querySelector(".engine [data-switch-yes]")`, "the confirm row");
  await shot("switch-02-confirm");
  await click(".engine [data-switch-yes]");
  await until(`${row("v9.0.3")}.textContent.includes("current")`, "v9.0.3 current", 30000);
  await until(`document.querySelector(".engine [data-previous]")?.textContent.includes("v9.0.1")`, "Previous version v9.0.1");
  await shot("switch-03-switched");

  await js(`${row("v9.0.2")}.querySelector("[data-switch]").click()`);
  await until(`document.querySelector(".engine [data-switch-yes]")`, "the confirm row");
  await click(".engine [data-switch-yes]");
  await until(`document.querySelector(".engine .err-line")?.textContent.includes("Back on v9.0.3")`, "the rollback and its reason", 30000);
  const err = await js(`document.querySelector(".engine .err-line").textContent`);
  if (!err.includes("libcudart")) throw new Error(`the reason is not plain: ${err}`);
  if (!(await js(`${row("v9.0.3")}.textContent.includes("current")`))) throw new Error("v9.0.3 is not current after the rollback");
  await shot("switch-04-rolled-back");

  await click(".engine [data-previous]");
  await until(`${row("v9.0.1")}.textContent.includes("current")`, "back on v9.0.1", 30000);
  await wait(300);
  await shot("switch-05-previous");
};
