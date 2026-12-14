// The SSH install smoke against a test box: E2E_SSH_TARGET (user@host) and E2E_SSH_ARGS (ssh options). The app has no
// Manager of its own to download: the bundled builds are the BASALT_MANAGER_BIN stand-in here; the
// install copies the box's build from there, checks its hash, starts it and pairs inside the session over SSH.
const { fits, nav } = require("./onb.cjs");

module.exports = async (h) => {
  const { js, click, until, shot } = h;
  const target = process.env.E2E_SSH_TARGET, args = process.env.E2E_SSH_ARGS || "";
  if (!target) throw new Error("set E2E_SSH_TARGET");
  await until(`document.querySelector("[data-obssh]")`, "the connect screen");
  await click("[data-obssh]");
  await until(`document.querySelector("[data-sshhost]")`, "the SSH screen");
  await fits(h, "ssh-00-setup");
  const [user, host] = target.split("@");
  await js(`(() => { for (const [sel, v] of [["[data-sshhost]", ${JSON.stringify(host)}], ["[data-sshuser]", ${JSON.stringify(user)}], ["[data-sshargs]", ${JSON.stringify(args)}]]) { const i = document.querySelector(sel); i.value = v; i.dispatchEvent(new Event("input", { bubbles: true })); } })()`);
  await click("[data-install]");
  await until(`document.querySelector(".obin .step[data-state=running]")`, "the install steps");
  await shot("ssh-01-installing");
  await until(`!document.querySelector(".machines.onb") || document.querySelector(".obin .err")`, "pairing over SSH", 120000);
  if (await js(`!!document.querySelector(".obin .err")`)) throw new Error(await js(`document.querySelector(".obin .err").textContent`));
  await until(`document.querySelector(".first h1") || document.querySelector("#view .page h1")`, "the paired machine's first page", 60000);
  await fits(h, "ssh-02-paired");
  await shot("ssh-02-paired");
  if (await js(`!!document.querySelector("#skip") && getComputedStyle(document.querySelector("#skip")).display !== "none"`)) await click("#skip");
  await nav(h, "settings");
  await until(`document.querySelector("#view .page")?.textContent.includes("Over SSH")`, "the server listed as over SSH in Settings");
  await shot("ssh-03-settings-servers");
  await nav(h, "engine");
  await until(`document.querySelector("#view .page .sub")?.textContent.includes("on ")`, "the engine page through the tunnel");
  await shot("ssh-04-engine");
};
