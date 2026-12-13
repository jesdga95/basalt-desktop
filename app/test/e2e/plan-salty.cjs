// Salty on his own model: the first launch shows Getting everything ready while the pinned files download from a
// loopback stand-in, moves on to the welcome by itself, and after pairing Salty answers from basalt-salty, the real CPU
// runtime, on this computer. The box is the stand-in engine's (fake-setup.cjs), so the app opens on its chat. A second launch is checked by salty.test.ts (the files are found checked, no screen).
module.exports = async (h) => {
  const { js, until, shot } = h;
  require("./fake-setup.cjs").prepare();
  await until(`document.querySelector(".onb .screen h1")?.textContent === "Getting everything ready."`, "the Getting everything ready screen", 20000);
  await until(`/ of .* GB/.test(document.querySelector(".onb .part span")?.textContent || "")`, "the download's progress", 20000);
  await shot("salty-01-getting-ready");
  if (await js(`!!document.querySelector(".onb button, .onb .actions")`)) throw new Error("the Getting ready screen shows a button while it runs");
  await until(`document.querySelector(".machines.onb [data-addr]")`, "the welcome after the download", 300000);
  await shot("salty-02-welcome");
  await require("./onb.cjs").pairBox(h);
  await js(`document.querySelector('[data-p="salty"]').click()`);
  await until(`document.querySelector("#drawer.on .sconv textarea")`, "Salty's panel");
  await js(`(() => { const t = document.querySelector("#drawer textarea"); t.value = "What is Basalt?"; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await until(`document.querySelector("#drawer .msg.u")`, "the question in Salty's panel", 10000);
  await until(`document.querySelector("#drawer .msg.a .meta") || document.querySelector("#drawer .msg.a .err")`, "Salty's answer", 300000);
  const r = await js(`({ err: document.querySelector("#drawer .msg.a .err")?.textContent || "", text: document.querySelector("#drawer .msg.a .ai.body")?.textContent || "", meta: document.querySelector("#drawer .msg.a .meta")?.textContent || "" })`);
  if (r.err) throw new Error(`Salty answered with an error: ${r.err}`);
  if (r.text.trim().length < 10) throw new Error(`Salty's answer is empty: ${JSON.stringify(r)}`);
  console.log(`recorded Salty: ${r.meta} | ${r.text.slice(0, 160).replace(/\s+/g, " ")}`);
  await shot("salty-03-answer");
};
