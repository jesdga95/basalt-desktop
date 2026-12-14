// The fit preview on a stand-in box of four cards (two RTX 5090s, two RTX 5060 Tis) and the stand-in engine
// (tools/fake-engine), whose plans run peer up to 4 cards and split up to 8: the fit dialog of a 4-card split shows a
// thin bar per card and one legend; in the settings a card alone that does not fit offers the bigger card and one more
// card, the fix adds it with the gpu-mode, All runs every card as split, and peer is one press away. The shots are of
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
  for (const id of ids) await until(`document.querySelector('.mrow[data-model="${id}"] .mfit .hs:not(.idle)')`, `the fit of ${id}`, 30000);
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

  // settings: every card, split picked; the gpu-mode offers what the model runs
  await click(`[data-msettings="Qwen4-35B-A3B"]`);
  await until(`document.querySelector(".dlg.live .dlg-live .fit-split.many") && !document.querySelector('.dlg [data-field="mode"]').hidden`, "the settings' split");
  const modes = await js(`[...document.querySelectorAll('.dlg [data-field="mode"] [data-opt]')].map((b) => b.dataset.opt).join(",")`);
  if (modes !== "peer,split") throw new Error(`the modes offered: ${modes}`);
  if ((await js(`document.querySelector('.dlg [data-opt="split"]').getAttribute("aria-pressed")`)) !== "true") throw new Error("split is not the mode picked");
  await shot("fake4-settings-split");
  // from All, an RTX 5060 Ti alone: no gpu-mode, and 1M fp16 does not fit
  await click(`.dlg [data-opt="2"]`);
  await until(`document.querySelector('.dlg [data-field="mode"]').hidden && document.querySelector(".dlg-live .hs.offline") && document.querySelectorAll(".dlg-live .fit-fix button").length === 3`, "the card alone not to fit", 15000);
  const fixes = await js(`[...document.querySelectorAll(".dlg-live .fit-fix button")].map((b) => b.textContent)`);
  for (const want of ["Use the RTX 5090", "Add the RTX 5090", "Use 256K context"]) if (!fixes.includes(want)) throw new Error(`no fix "${want}": ${fixes}`);
  await shot("fake4-settings-no");
  // adding the 5090 picks it beside the 5060 Ti, the gpu-mode with it, and it fits
  await js(`[...document.querySelectorAll(".dlg-live .fit-fix button")].find((b) => b.textContent === "Add the RTX 5090").click()`);
  await until(`document.querySelector('.dlg [data-opt="0"][aria-pressed="true"]') && document.querySelector('.dlg [data-opt="2"][aria-pressed="true"]') && !document.querySelector('.dlg [data-field="mode"]').hidden && document.querySelector(".dlg-live .hs.starting, .dlg-live .hs.ready")`, "the added card to make it fit", 15000);
  await shot("fake4-settings-added");
  // All, as peers: the main card and three peers
  await click(`.dlg [data-opt="all"]`);
  await click(`.dlg [data-opt="peer"]`);
  await until(`(document.querySelector(".dlg-live .fit-split")?.textContent || "").includes("4 cards, the main card and its peers") && document.querySelector(".dlg-live .hs.ready")`, "the four cards as peers", 15000);
  if ((await bars(".dlg-live")) < 4) throw new Error("the peers' split has no bar per card");
  await shot("fake4-settings-peer");
  await click(".dlg [data-dyes]");
  await until(`!document.querySelector(".dlg")`, "the dialog to close");
  await wait(300);
  const cfg = JSON.parse(fs.readFileSync(path.join(data, "basalt_config.json"), "utf8")).models[0];
  if (cfg.gpu !== "0,1,2,3" || cfg["gpu-mode"] !== "peer" || cfg["max-context"] !== 1048576) throw new Error(`the saved entry: ${JSON.stringify(cfg)}`);
};
