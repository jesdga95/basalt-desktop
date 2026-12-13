// Salty on the server's model: his panel says he needs a model while the engine is stopped (with Start the engine), then
// he answers through the same engine endpoint as the chat (the stand-in engine), with his own tools. The box is the
// stand-in engine's (fake-setup.cjs), so the app opens on its chat.
module.exports = async (h) => {
  const { js, click, until, shot } = h;
  const { data } = require("./fake-setup.cjs").prepare();
  // the stand-in engine under a real release's tag, so Salty's docs tools read that release's docs from GitHub
  const fs = require("node:fs"), path = require("node:path");
  fs.renameSync(path.join(data, "engines", "v9.0.1"), path.join(data, "engines", "v0.7.3"));
  fs.writeFileSync(path.join(data, "engines", "active"), "v0.7.3");
  await require("./onb.cjs").pairBox(h);
  await js(`document.querySelector('[data-p="salty"]').click()`);
  await until(`document.querySelector("#drawer.on .sconv textarea")`, "Salty's panel");
  if (await js(`!document.querySelector("#drawer [data-snew]").hidden`)) throw new Error("Salty's + shows on an empty conversation");
  if (await js(`!!document.querySelector("#drawer [data-think]")`)) throw new Error("Salty has a thinking picker");
  await until(`document.querySelector("#drawer .hi p")?.textContent === "Salty needs a model running on server."`, "Salty's line without a model", 20000);
  await until(`document.querySelector("#drawer [data-sstart]")`, "Start the engine in Salty's panel", 20000);
  await shot("salty-01-no-model");
  await click("#drawer [data-sstart]");
  await until(`document.querySelectorAll("#drawer .sq").length === 2`, "Salty's greeting once the model runs", 90000);
  // the two suggestions come from the live state (the agent picks them): on this box the stand-in doctor fails, and
  // a pack sits in the models folder that the config does not name
  await until(`[...document.querySelectorAll("#drawer .sq")].map((b) => b.textContent).join("|") === "Why is Basalt doctor failing?|Set up Qwen4-35B-A3B-NVFP4"`, "suggestions from the live state", 20000);
  await shot("salty-02-greeting");
  // the input: one 44 px row with the round send inside, dim until there is text; it grows to four lines, then scrolls
  const box = "#drawer .box";
  const inputOf = () => js(`(() => { const b = document.querySelector("${box}"), t = b.querySelector("textarea"), s = b.querySelector(".send"); return { h: Math.round(b.getBoundingClientRect().height), ta: Math.round(t.getBoundingClientRect().height), send: Math.round(s.getBoundingClientRect().width), off: s.disabled }; })()`);
  const empty = await inputOf();
  if (empty.h !== 44 || empty.send !== 28 || !empty.off) throw new Error(`Salty's empty input: ${JSON.stringify(empty)}`);
  await shot("salty-input-empty", box, 12);
  const type = (v) => js(`(() => { const t = document.querySelector("${box} textarea"); t.value = ${JSON.stringify(v)}; t.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await type("How do I give qwen4 a longer context?");
  if ((await inputOf()).off) throw new Error("Salty's send stays dim with text in the field");
  await shot("salty-input-typing", box, 12);
  await type("one\ntwo\nthree\nfour\nfive\nsix");
  const tall = await inputOf();
  if (tall.ta !== 88) throw new Error(`six lines should stop at four and scroll: ${JSON.stringify(tall)}`);
  await type("");
  await js(`(() => { const t = document.querySelector("#drawer textarea"); t.value = "What is Basalt?"; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await until(`document.querySelector("#drawer .msg.u")`, "the question in Salty's panel", 10000);
  await until(`document.querySelector("#drawer .msg.a .meta") || document.querySelector("#drawer .msg.a .err")`, "Salty's answer", 60000);
  const r = await js(`({ err: document.querySelector("#drawer .msg.a .err")?.textContent || "", text: document.querySelector("#drawer .msg.a .ai.body")?.textContent || "" })`);
  if (r.err) throw new Error(`Salty answered with an error: ${r.err}`);
  if (!r.text.includes("Hello from the fake engine.")) throw new Error(`Salty did not answer through the engine: ${JSON.stringify(r)}`);
  await shot("salty-03-answer");

// a narrow panel and a question that sends him to the docs: long mono paths and doc text stay inside the panel, the
  // steps are folded under "Worked for", and only the message list scrolls, up and down
  await h.resize(1000, 800);
  await js(`(() => { const t = document.querySelector("#drawer textarea"); t.value = "[docs] How do I write a qwen4 model entry in basalt_config.json, and which settings can it take?"; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await until(`document.querySelectorAll("#drawer .msg.a .meta").length >= 2 || document.querySelectorAll("#drawer .msg.a .err").length`, "Salty's second answer", 120000);
  const last = `[...document.querySelectorAll("#drawer .msg.a")].pop()`;
  if (!(await js(`!!${last}.querySelector(".steps [data-fold]")`))) throw new Error("Salty did not use a tool for a docs question; no steps to check");
  if (await js(`!!${last}.querySelector(".steps.open")`)) throw new Error("Salty's steps are not folded by default");
  await js(`${last}.querySelector(".ghead").click()`);
  await until(`${last}.querySelector(".steps.open")`, "the steps opened");
  for (let n = 0; n < 6; n++) await js(`(() => { const r = [...${last}.querySelectorAll(".srow:not(.open):not(:disabled)")][0]; if (r) r.click(); })()`);
  const m = await js(`(() => { const d = document.scrollingElement, p = document.querySelector("#drawer .pbody"), pane = document.querySelector("#drawer"), first = document.querySelector("#drawer .msg");
    return { doc: d.scrollWidth - d.clientWidth, docY: d.scrollHeight - d.clientHeight, list: p.scrollWidth - p.clientWidth, pane: pane.scrollWidth - pane.clientWidth,
      // anything past the panel's right edge that no box between it and the panel clips
      wide: [...pane.querySelectorAll("*")].filter((e) => { if (e.getBoundingClientRect().right <= pane.getBoundingClientRect().right + 1) return false;
        for (let a = e.parentElement; a && a !== pane; a = a.parentElement) if (getComputedStyle(a).overflowX !== "visible") return false; return true; }).map((e) => e.tagName + "." + e.className).slice(0, 5),
      firstTop: first.getBoundingClientRect().top - pane.getBoundingClientRect().top + p.scrollTop }; })()`);
  console.log(`recorded overflow ${JSON.stringify(m)}`);
  if (m.doc > 0 || m.docY > 0) throw new Error(`the app body scrolls: ${JSON.stringify(m)}`);
  if (m.list > 0 || m.pane > 0 || m.wide.length) throw new Error(`Salty's panel overflows sideways: ${JSON.stringify(m)}`);
  if (m.firstTop > 52 + 40) throw new Error(`the first message does not start under the bar: ${JSON.stringify(m)}`);
  await shot("salty-04-narrow-steps");
  // a doc step opens to the doc as text, not mono output, at most about twelve lines before it scrolls
  await js(`(() => { const r = [...${last}.querySelectorAll(".srow")].find((b) => !b.disabled && /doc/i.test(b.textContent)); r && r.click(); })()`);
  await until(`${last}.querySelector(".tdoc")`, "a doc step's text as markdown", 5000);
  const doc = await js(`(() => { const d = ${last}.querySelector(".tdoc"); return { h: d.getBoundingClientRect().height, font: getComputedStyle(d).fontFamily }; })()`);
  if (doc.h > 12 * 1.55 * 13.5 + 22 || /mono/i.test(doc.font)) throw new Error(`the doc step: ${JSON.stringify(doc)}`);
  await shot("salty-doc-step");

  // + starts over: his greeting and suggestions are back, with no dialog
  await h.resize(1440, 900);
  // while he answers, the send is a stop square
  await js(`(() => { const t = document.querySelector("${box} textarea"); t.value = "[slow] tell me"; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await until(`document.querySelector("${box} .send.stop")`, "the stop square while Salty answers", 10000);
  await shot("salty-input-answering", box, 12);
  await click(`${box} .send.stop`);
  await until(`!document.querySelector("${box} .send.stop")`, "Salty stopped", 10000);
  if (await js(`document.querySelector("#drawer [data-snew]").hidden`)) throw new Error("Salty's + is hidden with a conversation");
  await shot("salty-05-new-button");
  await js(`document.querySelector("#drawer [data-snew]").click()`);
  await until(`!document.querySelector("#drawer .msg") && document.querySelectorAll("#drawer .sq").length === 2`, "Salty's greeting again");
  if (await js(`!!document.querySelector(".dlg")`)) throw new Error("starting over asked first");
  if (await js(`!document.querySelector("#drawer [data-snew]").hidden`)) throw new Error("Salty's + still shows after starting over");
  await shot("salty-06-fresh");

  // the config editor asks Salty about the file as it stands; the config he answers with goes into the editor, not the file
  await require("./onb.cjs").nav(h, "settings");
  await until(`document.querySelector("[data-askcfg]") && document.querySelector(".cfgbar .chk")`, "the config editor with its checks", 20000);
  await shot("config-ask-icon", ".cfgline", 12);
  await click("[data-askcfg]");
  await until(`document.querySelector("#drawer [data-cfgall]")`, "Salty's config in his answer", 60000);
  await shot("config-ask-answer");
  const before = await js(`document.querySelector(".code textarea").value`);
  await click("#drawer [data-cfgall]");
  await until(`document.querySelector(".code textarea")?.value.includes("65536")`, "his config in the editor", 20000);
  if (before.includes("65536")) throw new Error("the editor had his change before Use in the editor");
  await until(`!document.querySelector("[data-save]").disabled`, "Save once his config checks", 20000);
  await shot("config-ask-applied", ".cfgbar", 12);
  // a broken file disables Save in grey, and its reason can go to Salty
  await js(`(() => { const t = document.querySelector(".code textarea"); t.value = t.value.replace(/}\s*$/, ""); t.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await until(`document.querySelector(".cfgbar [data-askchk]") && document.querySelector("[data-save]").disabled`, "the syntax error with Ask Salty", 10000);
  const grey = await js(`getComputedStyle(document.querySelector("[data-save]")).backgroundColor`);
  if (/255, 122, 61/.test(grey)) throw new Error(`a disabled Save stays orange: ${grey}`);
  await shot("config-ask-check", ".cfgbar", 12);
  // the status hex is 8 x 9 everywhere it shows, never scaled
  const hexes = await js(`[...document.querySelectorAll(".hs")].map((e) => { const r = e.getBoundingClientRect(); return r.width + "x" + r.height; })`);
  if (!hexes.length || hexes.some((x) => x !== "8x9")) throw new Error(`status hexes: ${hexes.join(" ")}`);
};
