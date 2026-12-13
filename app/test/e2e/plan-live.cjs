// The smoke with the GPU: from the first-run page, set up the recommended model with one click, then chat with it, watch
// the engine page live, ask Salty with his tools, and stop the engine from the model menu.
const typeAndSend = (box, text) => `(() => { const t = document.querySelector("${box} textarea"); t.value = ${JSON.stringify(text)}; t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`;
const goTo = (page) => `document.querySelector('[data-go="${page}"]').click()`;

module.exports = async ({ js, click, until, wait, shot }) => {
  await until(`document.querySelector(".machines, .first, .engine, .chat")`, "the first page");
  if (await js(`!!document.querySelector("[data-local]")`)) await click("[data-local]");
  await until(`!document.querySelector(".machines")`, "pairing this PC", 40000);
  if (await js(`!!document.querySelector(".first")`)) {
    await until(`document.querySelector("[data-setup]") && !document.querySelector("[data-setup]").disabled`, "the setup button", 60000);
    await shot("10-first-run");
    await click("[data-setup]");
    // setup waits for Continue, so a talk with Salty is never cut off
    await until(`document.querySelector("[data-continue]")`, "every part done", 900000);
    await click("[data-continue]");
  } else if (await js(`document.querySelector("#mdl .stx").textContent === "stopped"`)) {
    await click("#mdl"); await click('[data-op="start"]'); await click('[data-yes="start"]');
  }
  await until(`document.querySelector(".mdl.busy, .mdl.ready")`, "the engine starting", 60000);
  await js(goTo("engine"));
  await wait(4000);
  await shot("11-engine-loading");
  await until(`document.querySelector(".mdl.ready")`, "the model loaded", 600000);
  await wait(3000);
  await shot("12-engine-ready");

  await js(goTo("chat"));
  await until(`document.querySelector(".chat .cin textarea")`, "chat");
  await js(typeAndSend(".chat", "Write a short markdown note about basalt rock: a heading, three bullet points, a small table of two minerals with their hardness, and a two-line Python snippet that prints the word basalt."));
  await until(`document.querySelector(".chat .caret")`, "the reply streaming", 60000);
  await wait(1500);
  await shot("13-chat-streaming");
  await until(`!document.querySelector(".chat .caret") && document.querySelector(".chat .st")`, "the reply done", 300000);
  await shot("14-chat-done");

  await js(goTo("engine"));
  await wait(2500);
  await shot("15-engine-after-request");
  await click('[data-tab="hw"]');
  await wait(1500);
  await shot("16-engine-hardware");

  await click("[data-salty]");
  await js(typeAndSend("#drawer", "Can I run a 1M context on this card?"));
  await until(`document.querySelector("#drawer .worked, #drawer .caret")`, "Salty working", 60000);
  await wait(2000);
  await shot("17-salty-working");
  await until(`!document.querySelector("#drawer .caret") && document.querySelector("#drawer .st")`, "Salty's answer", 600000);
  await shot("18-salty-answer");
  await click("[data-sclose]");

  await click("#mdl");
  await wait(300);
  await shot("19-model-menu");
  await click('[data-op="stop"]');
  await wait(200);
  await shot("20-stop-confirm");
  await click('[data-yes="stop"]');
  await until(`document.querySelector("#mdl .stx").textContent === "stopped"`, "the engine stopped", 60000);
  await js(goTo("engine"));
  await wait(1500);
  await shot("21-engine-stopped");
};
