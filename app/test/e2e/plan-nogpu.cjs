// The smoke on a machine without a GPU (CI runners): the app opens on the connect screen, pairs by address with a Manager
// on 127.0.0.1 (test/e2e/box.sh bare; E2E_BOX_PORT, E2E_BOX_CODE) using a code pasted through the clipboard, names the
// missing GPU on the welcome with its way out, and then every page renders without an engine.
const { fits } = require("./onb.cjs");

module.exports = async (h) => {
  const { js, click, until, shot, paste, press } = h;
  const port = process.env.E2E_BOX_PORT, code = process.env.E2E_BOX_CODE;
  if (!port || !code) throw new Error("set E2E_BOX_PORT and E2E_BOX_CODE");
  await until(`document.querySelector(".machines.onb [data-addr]")`, "the connect screen");
  await fits(h, "01-connect");
  await shot("01-connect");
  await click("[data-addr]");
  await until(`document.querySelector("[data-host]")`, "the address field");
  await js(`(() => { const i = document.querySelector("[data-host]"); i.value = "127.0.0.1:${port}"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click("[data-addrgo]");
  await until(`document.querySelector("[data-code]")`, "the pair screen");
  await fits(h, "02-pair");
  await js(`document.querySelector('[data-code="0"]').focus()`);
  await paste(code);
  await press("Return");
  await until(`document.querySelector(".first h1")`, "the first page after pairing", 60000);
  await until(`document.querySelector(".first h1").textContent.includes("no NVIDIA GPU")`, "the missing GPU named", 20000);
  await until(`!!document.querySelector(".first [data-remote]")`, "the way to another machine", 5000);
  await fits(h, "03-no-gpu");
  await shot("03-first-run-no-gpu");
  await js(`document.body.classList.contains("onboarding")`);
  for (const [page, sel, name] of [["engine", ".engine .heroes", "05-engine"], ["machines", ".machines", "06-machines"], ["settings", ".settings textarea, .settings .cc pre", "07-settings"]]) {
    await click("[data-dots]");
    await click(`#pop [data-go="${page}"]`);
    await until(`document.querySelector("${sel}")`, page);
    await shot(name);
  }
  await click('#nav [data-go="models"]');
  await until(`document.querySelector(".models")`, "models");
  await shot("04-models");
};
