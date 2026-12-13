// The smoke without a model: pair a box's Manager by address (E2E_BOX_PORT, E2E_BOX_CODE; box.sh without `bare`, so it has
// a stand-in GPU), then every page as it looks before the engine runs, and Salty in book mode.
module.exports = async ({ js, click, until, shot, paste, press }) => {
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
  // the top bar has no navigation while onboarding: the menu leads out, and then every page is in the bar
  await click("[data-dots]");
  await click('#pop [data-go="engine"]');
  for (const [page, sel, name] of [["engine", ".engine .heroes", "04-engine"], ["models", ".models .mrow", "03-models"], ["machines", ".machines", "05-machines"]]) {
    if (page !== "engine") await click(`#nav [data-go="${page}"]`);
    await until(`document.querySelector("${sel}")`, page);
    await shot(name);
  }
  await click("[data-dots]");
  await click('#pop [data-go="settings"]');
  await until(`document.querySelector(".settings textarea, .settings .cc pre")`, "settings");
  await shot("06-settings");
  await click("[data-salty]");
  await js(`(() => { const t = document.querySelector("#drawer textarea"); t.value = "kv cache int8"; t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  // the stand-in engine ships no docs, so book mode answers that it found nothing, in the same panel
  await until(`document.querySelector("#drawer .cm.a")`, "Salty's book mode answer", 20000);
  await shot("07-salty-book-mode");
};
