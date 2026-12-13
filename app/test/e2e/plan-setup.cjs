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
  await until(`document.querySelector("#view .page .code textarea")`, "the config editor");
  // the config file: live syntax, a red mark on the error and its line, Save off until it parses again
  await js(`document.querySelector("#view .page .code").scrollIntoView({ block: "center" })`);
  await until(`[...document.querySelectorAll(".cfgbar .chk")].some((c) => c.textContent.includes("Syntax OK"))`, "Syntax OK");
  await until(`!document.querySelector(".cfgbar .hs.starting")`, "the server checks");
  await shot("06b-config-clean");
  const good = await js(`document.querySelector(".page .code textarea").value`);
  await js(`(() => { const t = document.querySelector(".page .code textarea"); t.value = t.value.replace(/,\\n/, "\\n"); t.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await until(`document.querySelector(".cfgbar .chk.bad")?.textContent.includes("Missing comma")`, "the syntax error, live", 3000);
  if (await js(`!document.querySelector(".page .code u.synerr") || !document.querySelector(".page .code .gut i.synerr")`)) throw new Error("the error is not marked in the editor");
  if (await js(`!document.querySelector(".cfgbar [data-save]").disabled`)) throw new Error("Save is on with a syntax error");
  await shot("06c-config-syntax-error");
  await js(`(() => { const t = document.querySelector(".page .code textarea"); t.value = ${JSON.stringify(good)}; t.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await until(`[...document.querySelectorAll(".cfgbar .chk")].some((c) => c.textContent.includes("Syntax OK"))`, "Syntax OK again");
  await click('[data-p="salty"]');
  await until(`document.querySelector("#drawer.on textarea")`, "Salty's panel");
  await js(`(() => { const t = document.querySelector("#drawer textarea"); t.value = "What does the KV cache do?"; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await until(`document.querySelector("#drawer .msg.a .meta, #drawer .msg.a .err")`, "Salty's answer", 300000);
  if (await js(`!!document.querySelector("#drawer .msg.a .err")`)) throw new Error(`Salty: ${await js(`document.querySelector("#drawer .msg.a .err").textContent`)}`);
  await shot("07-salty");
};
