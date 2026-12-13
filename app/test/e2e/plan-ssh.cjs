// The SSH install smoke against a test box: E2E_SSH_TARGET (user@host) and E2E_SSH_ARGS (ssh options). The app has no
// Manager of its own to download: BASALT_MANAGERS_DIR holds the bundled builds (tools/bundle-managers.mjs), the
// install copies the box's build from there, checks its hash, starts it and pairs inside the session over SSH.
const { fits } = require("./onb.cjs");

module.exports = async (h) => {
  const { js, click, until, shot } = h;
  const target = process.env.E2E_SSH_TARGET, args = process.env.E2E_SSH_ARGS || "";
  if (!target) throw new Error("set E2E_SSH_TARGET");
  if (!process.env.BASALT_MANAGERS_DIR) throw new Error("set BASALT_MANAGERS_DIR: the SSH install uses the bundled Managers");
  await until(`document.querySelector("[data-obssh]")`, "the connect screen");
  await click("[data-obssh]");
  await until(`document.querySelector("[data-sshhost]")`, "the SSH screen");
  await fits(h, "ssh-00-setup");
  const [user, host] = target.split("@");
  await js(`(() => { for (const [sel, v] of [["[data-sshhost]", ${JSON.stringify(host)}], ["[data-sshuser]", ${JSON.stringify(user)}], ["[data-sshargs]", ${JSON.stringify(args)}]]) { const i = document.querySelector(sel); i.value = v; i.dispatchEvent(new Event("input", { bubbles: true })); } })()`);
  await click("[data-install]");
  await until(`document.querySelector(".obin .note")`, "the install steps");
  await shot("ssh-01-installing");
  await until(`!document.querySelector(".machines.onb") || document.querySelector(".obin .err")`, "pairing over SSH", 120000);
  if (await js(`!!document.querySelector(".obin .err")`)) throw new Error(await js(`document.querySelector(".obin .err").textContent`));
  await until(`document.querySelector(".first h1, .engine .heroes")`, "the paired machine's first page", 60000);
  await fits(h, "ssh-02-paired");
  await shot("ssh-02-paired");
  await click("[data-dots]");
  await click('#pop [data-go="machines"]');
  await until(`[...document.querySelectorAll(".machines .mrow .fx")].some((e) => e.textContent.includes("over ssh") && e.textContent.includes("tunnel"))`, "the machine listed as over ssh with a tunnel");
  await shot("ssh-03-machines");
  await click("[data-dots]");
  await click('#pop [data-go="engine"]');
  await until(`document.querySelector(".engine .heroes")`, "the engine page through the tunnel");
  await shot("ssh-04-engine");
};
