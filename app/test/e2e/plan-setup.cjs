// The smoke without a model: pair a box's Manager by address (E2E_BOX_PORT, E2E_BOX_CODE; box.sh without `bare`, so it has
// a stand-in GPU), then, past Skip for now, every page as it looks before the engine runs, and Salty answering from his
// own model on this computer.
const { nav } = require("./onb.cjs");

module.exports = async (h) => {
  const { js, click, until, shot, paste, press } = h;
  const port = process.env.E2E_BOX_PORT, code = process.env.E2E_BOX_CODE;
  if (!port || !code) throw new Error("set E2E_BOX_PORT and E2E_BOX_CODE");
  await until(`document.querySelector(".machines.onb [data-addr]")`, "the connect screen");
  await click("[data-addr]");
  await until(`document.querySelector("[data-host]")`, "the address field");
  await js(`(() => { const i = document.querySelector("[data-host]"); i.value = "127.0.0.1:${port}"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click("[data-addrgo]");
  await until(`document.querySelector("[data-code]")`, "the pair screen");
  await js(`document.querySelector('[data-code="0"]').focus()`);
  await paste(code);
  await press("Return");
  await until(`document.querySelector(".first [data-setup]:not([disabled]), .first h1")`, "the welcome", 60000);
  await shot("02-welcome");
  // the welcome has one way out to the app as it is
  await click("#skip");
  await until(`!document.body.classList.contains("onboarding") && document.querySelector("#view .chatv")`, "the app past Skip for now");
  for (const [page, name] of [["models", "03-models"], ["engine", "04-engine"], ["settings", "06-settings"]]) {
    await nav(h, page);
    await shot(name);
  }
  await until(`document.querySelector("#view .page .editor textarea")`, "the config editor");
  await click('[data-p="salty"]');
  await until(`document.querySelector("#drawer.on textarea")`, "Salty's panel");
  await js(`(() => { const t = document.querySelector("#drawer textarea"); t.value = "What does the KV cache do?"; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await until(`document.querySelector("#drawer .msg.a .meta, #drawer .msg.a .err")`, "Salty's answer", 300000);
  if (await js(`!!document.querySelector("#drawer .msg.a .err")`)) throw new Error(`Salty: ${await js(`document.querySelector("#drawer .msg.a .err").textContent`)}`);
  await shot("07-salty");
};
