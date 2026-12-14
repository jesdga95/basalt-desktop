// Settings > API against a box on 127.0.0.1 (test/e2e/box.sh; E2E_BOX_PORT, E2E_BOX_CODE, E2E_API_PORT: the share port).
// Turns sharing on, checks the URLs, key, chips and snippets the section shows, turns the key requirement off, regenerates
// the key through the modal as a paired device, and turns sharing off again.
module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const port = Number(process.env.E2E_API_PORT);
  if (!port) throw new Error("set E2E_API_PORT");
  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "settings");
  const sec = `document.querySelector(".page .s-api")`;
  await until(`${sec}?.textContent.includes("Share the API on my network")`, "the API section");
  const text = () => js(`${sec}.textContent`);
  if (!(await text()).includes("Only this computer's Basalt app can reach the engine.")) throw new Error("the off line is missing");
  await shot("api-01-off", ".page .s-api");

  await click(".page .s-api [data-shareapi]");
  await until(`${sec}.querySelector("[data-sport]")`, "the port field", 60000);
  await js(`(() => { const i = ${sec}.querySelector("[data-sport]"); i.value = "80"; i.dispatchEvent(new Event("change", { bubbles: true })); })()`);
  await until(`${sec}.querySelector(".inl-err:not([hidden])")`, "the port error");
  await js(`(() => { const i = ${sec}.querySelector("[data-sport]"); i.value = "${port}"; i.dispatchEvent(new Event("change", { bubbles: true })); })()`);
  await until(`!${sec}.querySelector(".inl-err:not([hidden])") && ${sec}.textContent.includes(":${port}/v1")`, "the URLs on the new port", 60000);
  const t = await text();
  if (!t.includes("OpenAI") || !t.includes("Anthropic") || !t.includes("Model names")) throw new Error(`the section is missing rows: ${t}`);
  await shot("api-02-on", ".page .s-api");

  await js(`${sec}.querySelector("[data-more] summary")?.click()`);
  await wait(300);
  await shot("api-03-others", ".page .s-api");

  await js(`${sec}.querySelector("[data-snips] summary").click()`);
  await wait(300);
  if (/Key: [0-9a-f]{64}/.test(await text())) throw new Error("a snippet shows the key");
  await shot("api-04-snippets", ".page .s-api");

  // a paired device is told the key like the app on the box: the row shows it masked, Show reveals it, Regenerate replaces it
  const keyText = () => js(`${sec}.querySelector(".keyv")?.textContent ?? ""`);
  if (!(await text()).includes("Clients send it as their API key.")) throw new Error("the key row is wrong");
  if (/^[0-9a-f]{64}$/.test(await keyText())) throw new Error("the key is shown before Show");
  await click(".page .s-api [data-keyshow]");
  await until(`/^[0-9a-f]{64}$/.test(${sec}.querySelector(".keyv")?.textContent ?? "")`, "the key after Show");
  const before = await keyText();
  await shot("api-05-key", ".page .s-api");
  await click(".page .s-api [data-confirm='regen']");
  await until(`document.querySelector(".dlg [data-dyes]")`, "the regenerate modal");
  await shot("api-05-regenerate");
  await click(".dlg [data-dyes]");
  await until(`!${sec}.querySelector(".inl-err:not([hidden])") && !${sec}.querySelector(".keyv")?.textContent.includes("${before}") && ${sec}.querySelector("[data-keyshow]")`, "the new key", 60000);
  await click(".page .s-api [data-keyshow]");
  await until(`/^[0-9a-f]{64}$/.test(${sec}.querySelector(".keyv")?.textContent ?? "")`, "the new key shown");
  if ((await keyText()) === before) throw new Error("the key did not change");
  await shot("api-05-new-key", ".page .s-api");

  await click(".page .s-api [data-sharekey]");
  await until(`${sec}.textContent.includes("Anyone on your network can use this server's models.")`, "the warning", 60000);
  await shot("api-06-no-key", ".page .s-api");

  await click(".page .s-api [data-shareapi]");
  await until(`${sec}.textContent.includes("Only this computer's Basalt app can reach the engine.")`, "off again", 60000);
};
