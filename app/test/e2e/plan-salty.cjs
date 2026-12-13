// Salty on his own model: the first launch shows Getting everything ready while the pinned files download from a
// loopback stand-in, moves on to the welcome by itself, and after pairing Salty answers from basalt-salty, the real CPU
// runtime, on this computer. The box is the stand-in engine's (fake-setup.cjs), so the app opens on its chat. A second launch is checked by salty.test.ts (the files are found checked, no screen).
module.exports = async (h) => {
  const { js, until, shot } = h;
  const { data } = require("./fake-setup.cjs").prepare();
  // the stand-in engine under a real release's tag, so Salty's docs tools read that release's docs from GitHub
  const fs = require("node:fs"), path = require("node:path");
  fs.renameSync(path.join(data, "engines", "v9.0.1"), path.join(data, "engines", "v0.7.3"));
  fs.writeFileSync(path.join(data, "engines", "active"), "v0.7.3");
  await until(`document.querySelector(".onb .screen h1")?.textContent === "Getting everything ready."`, "the Getting everything ready screen", 20000);
  await until(`/ of .* GB/.test(document.querySelector(".onb .part em")?.textContent || "")`, "the download's progress", 20000);
  await until(`/^About .* left$/.test(document.querySelector(".onb .note")?.textContent || "")`, "the time left", 20000);
  await shot("salty-01-getting-ready");
  if (await js(`document.querySelector(".onb .screen h1")?.textContent === "Getting everything ready." && !!document.querySelector(".onb button")`)) throw new Error("the Getting ready screen shows a button while it runs");
  await until(`document.querySelector(".machines.onb [data-addr]")`, "the welcome after the download", 300000);
  await shot("salty-02-welcome");
  await require("./onb.cjs").pairBox(h);
  await js(`document.querySelector('[data-p="salty"]').click()`);
  await until(`document.querySelector("#drawer.on .sconv textarea")`, "Salty's panel");
  if (await js(`!document.querySelector("#drawer [data-snew]").hidden`)) throw new Error("Salty's + shows on an empty conversation");
  if (await js(`!!document.querySelector("#drawer [data-think]")`)) throw new Error("Salty has a thinking picker");
  await js(`(() => { const t = document.querySelector("#drawer textarea"); t.value = "What is Basalt?"; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await until(`document.querySelector("#drawer .msg.u")`, "the question in Salty's panel", 10000);
  await until(`document.querySelector("#drawer .msg.a .meta") || document.querySelector("#drawer .msg.a .err")`, "Salty's answer", 300000);
  const r = await js(`({ err: document.querySelector("#drawer .msg.a .err")?.textContent || "", text: document.querySelector("#drawer .msg.a .ai.body")?.textContent || "", meta: document.querySelector("#drawer .msg.a .meta")?.textContent || "" })`);
  if (r.err) throw new Error(`Salty answered with an error: ${r.err}`);
  if (r.text.trim().length < 10) throw new Error(`Salty's answer is empty: ${JSON.stringify(r)}`);
  console.log(`recorded Salty: ${r.meta} | ${r.text.slice(0, 160).replace(/\s+/g, " ")}`);
  await shot("salty-03-answer");

  // a narrow panel and a question that sends him to the docs: long mono paths and doc text stay inside the panel, the
  // steps are folded under "Worked for", and only the message list scrolls, up and down
  await h.resize(1000, 800);
  await js(`(() => { const t = document.querySelector("#drawer textarea"); t.value = "How do I write a qwen4 model entry in basalt_config.json, and which settings can it take?"; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await until(`document.querySelectorAll("#drawer .msg.a .meta").length >= 2 || document.querySelectorAll("#drawer .msg.a .err").length`, "Salty's second answer", 300000);
  const last = `[...document.querySelectorAll("#drawer .msg.a")].pop()`;
  if (!(await js(`!!${last}.querySelector(".steps")`))) throw new Error("Salty did not use a tool for a docs question; no steps to check");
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

  // + starts over: his greeting and suggestions are back, with no dialog
  await h.resize(1440, 900);
  if (await js(`document.querySelector("#drawer [data-snew]").hidden`)) throw new Error("Salty's + is hidden with a conversation");
  await shot("salty-05-new-button");
  await js(`document.querySelector("#drawer [data-snew]").click()`);
  await until(`!document.querySelector("#drawer .msg") && document.querySelectorAll("#drawer .sq").length === 2`, "Salty's greeting again");
  if (await js(`!!document.querySelector(".dlg")`)) throw new Error("starting over asked first");
  if (await js(`!document.querySelector("#drawer [data-snew]").hidden`)) throw new Error("Salty's + still shows after starting over");
  await shot("salty-06-fresh");
};
