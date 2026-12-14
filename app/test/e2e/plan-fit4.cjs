// The fit preview on a stand-in box of four cards (two RTX 5090s, two RTX 5060 Tis) and the stand-in engine
// (tools/fake-engine), whose plans run peer up to 4 cards and split up to 8: the fit dialog of a 4-card split shows a
// thin bar per card and one legend; in the settings a card alone that does not fit offers the bigger card and one more
// card, the fix adds it with the card mode, every card runs as split, and peer is one menu away. The shots are of
// fake plans.
// Needs the same variables as plan-agent.cjs, on a box made with E2E_BOX_GPU=fake-gpu-four. Nothing is fetched from the
// internet.
const fs = require("node:fs");
const path = require("node:path");

module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const { data } = require("./fake-setup.cjs").prepare();
  const docs = path.join(data, "engines", "v9.0.1", "docs", "models");
  fs.mkdirSync(docs, { recursive: true });
  const all = JSON.parse(fs.readFileSync(path.join(__dirname, "fake-engine-docs", "models.json"), "utf8"));
  const ids = ["Qwen4-35B-A3B", "Qwen3.8-27B"];
  fs.writeFileSync(path.join(docs, "models.json"), JSON.stringify({ models: all.models.filter((m) => ids.includes(m.id)) }));
  for (const id of ids) fs.writeFileSync(path.join(data, "models", `${id}-NVFP4.basalt`), "");
  const pack = path.join(data, "models", "Qwen4-35B-A3B-NVFP4.basalt");
  const entry = { alias: "qwen4", model: pack, "max-context": 1048576, kv: "fp16", gpu: "0,1,2,3", "gpu-mode": "split" };
  fs.writeFileSync(path.join(data, "basalt_config.json"), JSON.stringify({ models: [entry] }, null, 2));
  const Q = `.mrow[data-model="Qwen4-35B-A3B"]`;
  const bars = (scope) => js(`document.querySelectorAll('${scope} .fit-mid').length`);

  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "models");
  for (const id of ids) await until(`document.querySelector('.mrow[data-model="${id}"] .mfit .hs:not(.idle):not(.starting)')`, `the fit of ${id}`, 30000);
  const text = await js(`document.querySelector('${Q} .mfit > span:last-child').textContent`);
  if (text !== "Fits · 1M context") throw new Error(`the row says: ${text}`);
  await shot("fake4-catalog");

  // the fit dialog of the 4-card split: a thin bar per card (and RAM's when it holds experts), one legend
  await click(`${Q} > div`);
  await until(`document.querySelector(".fit-dlg .fit-split.many")`, "the open split");
  if ((await bars(".fit-dlg")) < 4 || (await js(`document.querySelectorAll(".fit-dlg .fit-legend").length`)) !== 1) throw new Error("the split is not a bar per card and one legend");
  if (!(await js(`document.querySelector(".fit-dlg .fit-split").textContent`)).includes("4 cards, the layers divided between them (split)")) throw new Error("the split does not say how the cards run");
  if (await js(`document.querySelectorAll(".list .fit-mid, .list .fit-big, .list .fit-split").length`)) throw new Error("the list shows bars");
  await shot("fake4-fit-dialog");
  await click(`.fit-dlg [data-x]`);
  await until(`!document.querySelector(".fit-dlg")`, "the fit dialog to close");

  // settings: every card, split picked; the card mode offers what the model runs
  const on = (v) => js(`document.querySelector('.ms-menu [data-k="gpu"][data-v="${v}"]').getAttribute("aria-selected") === "true"`);
  /** The cards menu set to these cards (the menu stays open while they are toggled), then closed. */
  const cards = async (want) => {
    await click(`.dlg [data-open="gpu"]`);
    for (const v of want) if (!(await on(v))) await click(`.ms-menu [data-k="gpu"][data-v="${v}"]`);
    for (const v of ["0", "1", "2", "3"]) if (!want.includes(v) && (await on(v))) await click(`.ms-menu [data-k="gpu"][data-v="${v}"]`);
    await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
    await until(`!document.querySelector(".ms-menu") && document.querySelector(".dlg.ms")`, "the cards menu to close");
  };
  await click(`[data-msettings="Qwen4-35B-A3B"]`);
  await until(`document.querySelectorAll(".ms-plan .ms-crow").length >= 4 && document.querySelector('.dlg [data-open="mode"]')`, "the settings' plan");
  if ((await js(`document.querySelectorAll(".ms-plan .ms-legend").length`)) !== 1) throw new Error("the cards' rows do not share one legend");
  if ((await js(`document.querySelector('.dlg [data-open="gpu"] b').textContent`)) !== "All 4 cards") throw new Error("the cards field does not say All 4 cards");
  if ((await js(`document.querySelector('.dlg [data-open="mode"] b').textContent`)) !== "Split") throw new Error("split is not the mode picked");
  await click(`.dlg [data-open="mode"]`);
  const modes = await js(`[...document.querySelectorAll('.ms-menu [data-k="mode"]:not(:disabled)')].map((b) => b.dataset.v).join(",")`);
  if (modes !== "peer,split") throw new Error(`the modes offered: ${modes}`);
  await click(`.dlg [data-open="mode"]`);
  await shot("fake4-settings-split");
  // an RTX 5060 Ti alone: no card mode, and 1M fp16 does not fit
  await cards(["2"]);
  await until(`!document.querySelector('.dlg [data-open="mode"]') && document.querySelectorAll(".ms-plan .fit-fix button").length === 3`, "the card alone not to fit", 15000);
  const fixes = await js(`[...document.querySelectorAll(".ms-plan .fit-fix button")].map((b) => b.textContent)`);
  for (const want of ["Use the RTX 5090", "Add the RTX 5090", "Use 256K context"]) if (!fixes.includes(want)) throw new Error(`no fix "${want}": ${fixes}`);
  await shot("fake4-settings-no");
  // adding the 5090 picks it beside the 5060 Ti, the card mode with it, and it fits
  await js(`[...document.querySelectorAll(".ms-plan .fit-fix button")].find((b) => b.textContent === "Add the RTX 5090").click()`);
  await until(`document.querySelector('.dlg [data-open="gpu"] b').textContent === "0 · 5090 + 2 · 5060 Ti" && document.querySelector('.dlg [data-open="mode"]') && document.querySelector(".ms-plan .ms-verdict") && !document.querySelector(".ms-plan .fit-fix")`, "the added card to make it fit", 15000);
  await shot("fake4-settings-added");
  // every card, as peers
  await cards(["0", "1", "2", "3"]);
  await click(`.dlg [data-open="mode"]`);
  await click(`.ms-menu [data-k="mode"][data-v="peer"]`);
  await until(`document.querySelector('.dlg [data-open="mode"] b').textContent === "Peer" && document.querySelectorAll(".ms-plan .ms-crow").length >= 4 && !document.querySelector(".ms-plan[aria-busy]")`, "the four cards as peers", 15000);
  await shot("fake4-settings-peer");
  await click(".dlg [data-save]");
  await until(`!document.querySelector(".dlg")`, "the dialog to close");
  await wait(300);
  const cfg = JSON.parse(fs.readFileSync(path.join(data, "basalt_config.json"), "utf8")).models[0];
  if (cfg.gpu !== "0,1,2,3" || cfg["gpu-mode"] !== "peer" || cfg["max-context"] !== 1048576) throw new Error(`the saved entry: ${JSON.stringify(cfg)}`);
};
