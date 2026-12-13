// The SSH install smoke against a test box: E2E_SSH_TARGET (user@host) and E2E_SSH_ARGS (ssh options). Installs the
// Manager over SSH, pairs inside the session, and opens the machine's pages through the SSH tunnel.
module.exports = async ({ js, click, until, shot }) => {
  const target = process.env.E2E_SSH_TARGET, args = process.env.E2E_SSH_ARGS || "";
  if (!target) throw new Error("set E2E_SSH_TARGET");
  await until(`document.querySelector("[data-obssh], [data-ssh]")`, "the machines page");
  // a first launch with nothing paired is the remote onboarding: pick "a box with no Basalt yet"
  if (await js(`!!document.querySelector("[data-obssh]")`)) { await shot("ssh-00-remote-onboarding"); await click("[data-obssh]"); }
  await until(`document.querySelector("[data-ssh]")`, "the SSH step");
  await js(`(() => { for (const [sel, v] of [["[data-ssh]", ${JSON.stringify(target)}], ["[data-sshargs]", ${JSON.stringify(args)}]]) { const i = document.querySelector(sel); i.value = v; i.dispatchEvent(new Event("input", { bubbles: true })); } })()`);
  await click("[data-install]");
  await until(`document.querySelector(".steps")`, "the install steps");
  await shot("ssh-01-installing");
  await until(`!document.querySelector(".machines") || document.querySelector(".err-line")`, "pairing over SSH", 120000);
  if (await js(`!!document.querySelector(".err-line")`)) throw new Error(await js(`document.querySelector(".err-line").textContent`));
  await until(`document.querySelector(".first h1, .engine .heroes")`, "the paired machine's first page", 60000);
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
