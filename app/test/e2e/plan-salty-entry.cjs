// With the GPU and a configured model: start the engine, ask Salty for a config change, open his snippet as a config
// diff, and stop the engine. The config is never saved.
const typeAndSend = (box, text) => `(() => { const t = document.querySelector("${box} textarea"); t.value = ${JSON.stringify(text)}; t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`;

module.exports = async ({ js, click, until, wait, shot }) => {
  await until(`document.querySelector("#mdl .stx")`, "the model control", 60000);
  if (await js(`document.querySelector("#mdl .stx").textContent === "stopped"`)) {
    await click("#mdl"); await click('[data-op="start"]'); await click('[data-yes="start"]');
  }
  await until(`document.querySelector(".mdl.ready")`, "the model loaded", 600000);
  await click("[data-salty]");
  await js(typeAndSend("#drawer", "I want a 131072 token context and the int8 KV cache on this model. What should I change in the config?"));
  await until(`!document.querySelector("#drawer .caret") && document.querySelector("#drawer .st")`, "Salty's answer", 600000);
  await shot("salty-01-entry-answer");
  await until(`document.querySelector("#drawer [data-entry]")`, "an entry Salty's answer offers as a config diff", 1000);
  await click("#drawer [data-entry]");
  await until(`document.querySelector(".settings .diff, .settings [data-discard]")`, "the config diff", 20000);
  await wait(800);
  await shot("salty-02-config-diff");
  await click("[data-sclose]");
  await click("#mdl"); await click('[data-op="stop"]'); await click('[data-yes="stop"]');
  await until(`document.querySelector("#mdl .stx").textContent === "stopped"`, "the engine stopped", 60000);
};
