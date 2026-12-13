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

module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const data = process.env.E2E_MANAGER_DATA;
  if (!data) throw new Error("set E2E_MANAGER_DATA");
  for (const [tag, ok] of [["v9.0.1", true], ["v9.0.2", false], ["v9.0.3", true]]) fake(data, tag, ok);
  fs.writeFileSync(path.join(data, "engines", "active"), "v9.0.1");
  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "engine");
  await click(".page [data-versions]");
  const row = (tag) => `[...document.querySelectorAll(".page .eng-ver .mrow")].find((r) => r.querySelector("b").textContent === "Basalt ${tag}")`;
  await until(`${row("v9.0.3")}?.querySelector("[data-switch]")`, "v9.0.3 with Switch", 30000);
  await shot("switch-01-versions");

  await js(`${row("v9.0.3")}.querySelector("[data-switch]").click()`);
  await until(`document.querySelector(".page [data-switch-yes]")`, "the confirm row");
  await shot("switch-02-confirm");
  await click(".page [data-switch-yes]");
  await until(`${row("v9.0.3")}?.querySelector(".tag")?.textContent === "Current"`, "v9.0.3 current", 30000);
  await until(`document.querySelector(".page [data-previous]")?.textContent.includes("v9.0.1")`, "Go back to v9.0.1");
  await shot("switch-03-switched");

  await js(`${row("v9.0.2")}.querySelector("[data-switch]").click()`);
  await until(`document.querySelector(".page [data-switch-yes]")`, "the confirm row");
  await click(".page [data-switch-yes]");
  await until(`document.querySelector(".page .eng-ver .err")?.textContent.includes("libcudart")`, "the rollback and its plain reason", 30000);
  await until(`${row("v9.0.3")}?.querySelector(".tag")?.textContent === "Current"`, "v9.0.3 current after the rollback", 10000);
  await shot("switch-04-rolled-back");

  await click(".page [data-previous]");
  await until(`${row("v9.0.1")}?.querySelector(".tag")?.textContent === "Current"`, "back on v9.0.1", 30000);
  await wait(300);
  await shot("switch-05-previous");
};
