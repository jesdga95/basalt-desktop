// The fit preview on the stand-in engine, which answers --gpu-plan with a memory section (tools/fake-engine): every model
// row gets the engine's verdict in a few words (no bars), a row opens a dialog with the full split and the KV formats'
// longest context, and a model's settings show the split of the draft, which changes with it; a draft that does not fit
// offers the changes that make it fit (the engine plans each card change first), and one of them, pressed, makes it fit.
// Needs the same variables as plan-agent.cjs, on a box made with E2E_BOX_GPU=fake-gpu-two (two cards). Every pack here
// is in the box's models folder, so nothing is fetched from the internet.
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
  fs.writeFileSync(path.join(data, "basalt_config.json"), JSON.stringify({ models: [{ alias: "qwen4", model: pack, "max-context": 131072, kv: "int8", gpu: "0" }] }, null, 2));
  const Q = `.mrow[data-model="Qwen4-35B-A3B"]`;

  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "models");
  // each row: the verdict's mark and a few words, no bars
  for (const id of ids) await until(`document.querySelector('.mrow[data-model="${id}"] .mfit .hs:not(.idle)')`, `the fit of ${id}`, 30000);
  const text = await js(`document.querySelector('${Q} .mfit > span:last-child').textContent`);
  if (!/^(Fits|Experts in RAM) · (\d+K|1M) context$/.test(text)) throw new Error(`the row says: ${text}`);
  if (await js(`document.querySelectorAll('.mfit .fit-mid, .mfit .fit-big').length`) > 0) throw new Error("a row has bars");
  await shot("fit-catalog");
  await shot("fit-row", `${Q} .mfit`, 8);

  // the row's fit opens a dialog with the split and the KV formats; the list never expands
  await click(`${Q} [data-fit]`);
  await until(`document.querySelector(".fit-dlg .fit-split .fit-big") && document.querySelectorAll(".fit-dlg .fit-kv tbody tr").length === 3`, "the open split");
  if (!(await js(`document.querySelector(".fit-dlg .fit-head").textContent`)).includes("RTX 5090")) throw new Error("the split names no card");
  await shot("fit-dialog");
  await click(`.fit-dlg [data-x]`);
  await until(`!document.querySelector(".fit-dlg")`, "the fit dialog to close");

  // the settings' live split: one card, 1M context and fp16 KV do not fit on the 5060 Ti
  await click(`[data-msettings="Qwen4-35B-A3B"]`);
  await until(`document.querySelector(".dlg.live .dlg-live .fit-verdict .hs.ready")`, "the settings' split");
  await js(`(() => { const i = document.querySelector('.dlg input[name="ctx"]'); i.value = "1048576"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click(`.dlg [data-opt="fp16"]`);
  await click(`.dlg [data-opt="1"]`); // both cards (All): the gpu-mode shows, the modes the model runs
  await until(`!document.querySelector('.dlg [data-field="mode"]').hidden && document.querySelector('.dlg [data-opt="split"]')`, "the gpu-mode choice");
  await click(`.dlg [data-opt="1"]`); // from All, the 5060 Ti alone: no gpu-mode
  await until(`document.querySelector('.dlg [data-field="mode"]').hidden && document.querySelector(".dlg-live .hs.offline") && document.querySelectorAll(".dlg-live .fit-fix button").length === 3`, "the draft not to fit", 15000);
  const fixes = await js(`[...document.querySelectorAll(".dlg-live .fit-fix button")].map((b) => b.textContent)`);
  for (const want of ["Use the RTX 5090", "Add the RTX 5090", "Use 256K context"]) if (!fixes.includes(want)) throw new Error(`no fix "${want}": ${fixes}`);
  await shot("fit-settings-no");
  await js(`[...document.querySelectorAll(".dlg-live .fit-fix button")].find((b) => b.textContent === "Add the RTX 5090").click()`);
  await until(`document.querySelector(".dlg-live .hs.starting, .dlg-live .hs.ready") && document.querySelector('.dlg [data-opt="all"][aria-pressed="true"]') && !document.querySelector('.dlg [data-field="mode"]').hidden`, "the fix to make it fit", 15000);
  await shot("fit-settings-fixed");
  await click(".dlg [data-dyes]");
  await until(`!document.querySelector(".dlg")`, "the dialog to close");
  await wait(300);
  const cfg = JSON.parse(fs.readFileSync(path.join(data, "basalt_config.json"), "utf8")).models[0];
  if (cfg.kv !== "fp16" || cfg["max-context"] !== 1048576 || cfg.gpu !== "0,1" || cfg["gpu-mode"] !== "peer") throw new Error(`the saved entry: ${JSON.stringify(cfg)}`);
};
