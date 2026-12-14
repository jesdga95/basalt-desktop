// The fit preview on the stand-in engine, which answers --gpu-plan with a memory section (tools/fake-engine): every model
// row gets the engine's verdict and a bar per card, a row opens to the full split and the KV formats' longest context,
// and a model's settings show the split of the draft, which changes with it; a draft that does not fit offers the
// changes that make it fit, and one of them, pressed, makes it fit.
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
  // each row: the verdict's mark, a bar per card, the longest context
  for (const id of ids) await until(`document.querySelector('.mrow[data-model="${id}"] .mfit .hs:not(.idle)')`, `the fit of ${id}`, 30000);
  const text = await js(`document.querySelector('${Q} .mfit').textContent`);
  if (!/\dK context|1M context/.test(text)) throw new Error(`the row says no context: ${text}`);
  if (await js(`document.querySelectorAll('${Q} .mfit .fit-bar').length`) < 1) throw new Error("the row has no card bar");
  await shot("fit-catalog");
  await shot("fit-row", `${Q} .mfit`, 8);

  // a row opens to the split and the KV formats
  await click(`${Q} > div`);
  await until(`document.querySelector(".mopen .fit-split .fit-big") && document.querySelectorAll(".mopen .fit-kv tbody tr").length === 3`, "the open split");
  if (!(await js(`document.querySelector(".mopen .fit-head").textContent`)).includes("RTX 5090")) throw new Error("the split names no card");
  await shot("fit-open");
  await click(`${Q} > div`);
  await until(`!document.querySelector(".mopen")`, "the split to close");

  // the settings' live split: one card, 1M context and fp16 KV do not fit on the 5060 Ti
  await click(`[data-msettings="Qwen4-35B-A3B"]`);
  await until(`document.querySelector(".dlg.live .dlg-live .fit-verdict .hs.ready")`, "the settings' split");
  await js(`(() => { const i = document.querySelector('.dlg input[name="ctx"]'); i.value = "1048576"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click(`.dlg [data-opt="fp16"]`);
  await click(`.dlg [data-opt="1"]`); // both cards (All), then from All the 5060 Ti alone
  await click(`.dlg [data-opt="1"]`);
  await until(`document.querySelector(".dlg-live .hs.offline")`, "the draft not to fit", 15000);
  const fixes = await js(`[...document.querySelectorAll(".dlg-live .fit-fix [data-setv]")].map((b) => b.textContent)`);
  for (const want of ["Use the RTX 5090", "Use 256K context", "Switch KV to nvfp4"]) if (!fixes.includes(want)) throw new Error(`no fix "${want}": ${fixes}`);
  await shot("fit-settings-no");
  await click(`.dlg-live [data-setv="kv"]`);
  await until(`document.querySelector(".dlg-live .hs.starting, .dlg-live .hs.ready") && document.querySelector('.dlg [data-opt="nvfp4"][aria-pressed="true"]')`, "the fix to make it fit", 15000);
  await shot("fit-settings-fixed");
  await click(".dlg [data-dyes]");
  await until(`!document.querySelector(".dlg")`, "the dialog to close");
  await wait(300);
  const cfg = JSON.parse(fs.readFileSync(path.join(data, "basalt_config.json"), "utf8")).models[0];
  if (cfg.kv !== "nvfp4" || cfg["max-context"] !== 1048576 || cfg.gpu !== "1" || cfg["gpu-mode"] !== undefined) throw new Error(`the saved entry: ${JSON.stringify(cfg)}`);
};
