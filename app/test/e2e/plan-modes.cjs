// A model's settings by the kind of model, on the stand-in engine (tools/fake-engine) and a box of two cards: a dense
// model's second card defaults to Split and Peer says "Prompt help", a mixture of experts keeps Peer ("Expert overflow");
// all cards picked on an entry with no gpu name the cards (the engine reads an unset gpu as one card and refuses a mode
// beside it); the engine's refusals reach the plan panel in the app's words; and a KV pool, which backs almost nothing
// at start, still shows its room in the bar. With BASALT_FAKE_KV_POOL set the Qwen4 plan is one too (only its shots run).
// Needs the same variables as plan-agent.cjs, on a box made with E2E_BOX_GPU=fake-gpu-two.
const fs = require("node:fs");
const path = require("node:path");

module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const { data } = require("./fake-setup.cjs").prepare();
  const docs = path.join(data, "engines", "v9.0.1", "docs", "models");
  fs.mkdirSync(docs, { recursive: true });
  const all = JSON.parse(fs.readFileSync(path.join(__dirname, "fake-engine-docs", "models.json"), "utf8"));
  const ids = ["Qwen4-35B-A3B", "Qwen3.8-27B", "Qwen3.6-35B-A3B", "Gemma-4-12B"];
  fs.writeFileSync(path.join(docs, "models.json"), JSON.stringify({ models: all.models.filter((m) => ids.includes(m.id)) }));
  const pack = (id) => path.join(data, "models", `${id}-NVFP4.basalt`);
  for (const id of ids) fs.writeFileSync(pack(id), "");
  const pool = !!process.env.BASALT_FAKE_KV_POOL;
  fs.writeFileSync(path.join(data, "basalt_config.json"), JSON.stringify({ models: [
    { alias: "qwen4", model: pack("Qwen4-35B-A3B"), "max-context": pool ? 1048576 : 131072, kv: pool ? "fp16" : "int8", gpu: "0" },
    { alias: "qwen38", model: pack("Qwen3.8-27B"), "max-context": 131072, kv: "int8" },
    { alias: "qwen36", model: pack("Qwen3.6-35B-A3B"), "max-context": 262144, kv: "fp16", gpu: "0" },
    { alias: "gemma4", model: pack("Gemma-4-12B"), "max-context": 65536, kv: "int8", gpu: "0" },
  ] }, null, 2));
  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "models");
  const open = async (id) => {
    await until(`document.querySelector('[data-msettings="${id}"]')`, `${id}'s settings button`, 30000);
    await click(`[data-msettings="${id}"]`);
    await until(`document.querySelector(".ms-plan .ms-verdict, .ms-plan h3:not([aria-busy])") && !document.querySelector(".ms-plan[aria-busy]")`, "the plan", 30000);
  };
  const close = async () => { await click(".dlg [data-cancel-settings]"); await until(`!document.querySelector(".dlg")`, "the dialog to close"); };
  const text = (sel) => js(`(document.querySelector(${JSON.stringify(sel)}) || {}).textContent || ""`);
  const planTitle = () => text(".ms-plan h3");
  const cardsOn = async () => { await click('.dlg [data-open="gpu"]'); await click('.dlg [data-k="gpu"][data-v="1"]'); await until(`document.querySelector('.dlg [data-open="mode"]')`, "the card mode"); };
  const settled = (what) => until(`!document.querySelector(".ms-plan[aria-busy]") && document.querySelector(".ms-plan .ms-verdict, .ms-plan h3")`, what, 30000);
  const fresh = async () => { await wait(1500); await settled("the plan"); };
  const noRefusal = async (what) => { if ((await planTitle()) === "Can't start like this") throw new Error(`${what}: the plan is a refusal: ${await text(".ms-plan .ms-empty p")}`); };

  const kvLegend = async () => /KV (\d+(\.\d)?) GB/.exec(await text(".ms-plan .ms-legend"));
  /** The Preallocate switch: off, the KV backed now; on, the whole context's, one figure either way. */
  const preallocate = async () => {
    const sw = '.dlg [data-sw="pool"]';
    if (!(await js(`!!document.querySelector('${sw}')`))) throw new Error("a model with a KV pool has no Preallocate switch");
    if ((await text(`${sw} small`)) !== "Grows as used" || (await js(`document.querySelector('${sw}').getAttribute("aria-checked")`)) !== "false") throw new Error("Preallocate is not off");
    const now = await kvLegend();
    if (!now || /now|full/.test(await text(".ms-plan .ms-legend"))) throw new Error(`the KV legend: ${await text(".ms-plan .ms-legend")}`);
    await shot("preallocate-off");
    await click(sw);
    await fresh();
    if ((await text(`${sw} small`)) !== "Full context held") throw new Error("Preallocate does not say it holds the context");
    const full = await kvLegend();
    if (!full || !(Number(full[1]) > Number(now[1]))) throw new Error(`on holds no more KV than off: ${now?.[0]} -> ${full?.[0]}`);
    await shot("preallocate-on");
    await click(sw);
    await fresh();
  };

  if (pool) {
    // a KV pool: the cache is in the bar, the part backed now solid and the room it grows into faint
    await open("Qwen3.6-35B-A3B");
    await settled("the pool's plan");
    await preallocate();
    await shot("pool-inside-one-card");
    await close();
    await open("Qwen4-35B-A3B");
    await cardsOn();
    await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
    await fresh();
    if (!/when full$/.test(await text(".ms-verdict p")) && (await text(".ms-verdict")).includes("Experts in RAM")) throw new Error(`the subline: ${await text(".ms-verdict p")}`);
    await shot("pool-moe-peer");
    await close();
    return;
  }

  // a dense model on an entry with no gpu: one card, then both cards default to Split and the plan is a plan
  await open("Qwen3.8-27B");
  if ((await text('.dlg [data-open="gpu"] b')) !== "RTX 5090" || (await js(`!!document.querySelector('.dlg [data-open="mode"]')`))) throw new Error("an unset gpu is not one card");
  if (await js(`!!document.querySelector('.dlg [data-sw="pool"]')`)) throw new Error("a model with no KV pool has a Preallocate switch");
  await shot("dense-1card");
  await cardsOn();
  if ((await text('.dlg [data-open="mode"] b')) !== "Split" || (await text('.dlg [data-open="mode"] small')) !== "Layers divided") throw new Error("a dense model's second card does not default to Split");
  await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
  await fresh();
  await noRefusal("dense, both cards");
  await shot("dense-2cards");
  await click('.dlg [data-open="mode"]');
  if (!(await js(`[...document.querySelectorAll('.ms-menu [data-k="mode"] small')].map((s) => s.textContent).join() === "Prompt help,Layers divided"`))) throw new Error("the dense mode hints are wrong");
  await shot("mode-menu-dense");
  await click('.dlg [data-k="mode"][data-v="peer"]');
  await fresh();
  await noRefusal("dense, peer");
  if ((await text('.dlg [data-open="mode"] small')) !== "Prompt help") throw new Error("peer on a dense model is not Prompt help");
  await shot("dense-peer");
  await click(".dlg [data-save]");
  await until(`!document.querySelector(".dlg")`, "the dialog to close");
  await wait(300);
  const saved = JSON.parse(fs.readFileSync(path.join(data, "basalt_config.json"), "utf8")).models.find((m) => m.alias === "qwen38");
  if (saved.gpu !== "0,1" || saved["gpu-mode"] !== "peer") throw new Error(`the saved entry: ${JSON.stringify(saved)}`);

  // a mixture of experts keeps Peer, and its hint is the experts'
  await open("Qwen4-35B-A3B");
  await cardsOn();
  if ((await text('.dlg [data-open="mode"] b')) !== "Peer" || (await text('.dlg [data-open="mode"] small')) !== "Expert overflow") throw new Error("a mixture of experts' second card is not Peer");
  await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
  await fresh();
  await noRefusal("moe, peer");
  await shot("moe-2cards-peer");
  await click('.dlg [data-open="mode"]');
  if (!(await js(`[...document.querySelectorAll('.ms-menu [data-k="mode"] small')].map((s) => s.textContent).join() === "Expert overflow,Layers divided"`))) throw new Error("the moe mode hints are wrong");
  await shot("mode-menu-moe");
  await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
  await close();

  // the engine's refusal in the app's words, its own text only on hover when the app has none
  await open("Gemma-4-12B");
  await cardsOn();
  await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
  await until(`document.querySelector(".ms-plan h3") && document.querySelector(".ms-plan h3").textContent === "Can't start like this"`, "the refusal", 30000);
  const line = await text(".ms-plan .ms-empty p");
  if (/gpu-mode|engine|gpu names/.test(line) || line.split(" ").length > 4) throw new Error(`the refusal is not in the app's words: ${line}`);
  await shot("refusal");
  await close();

  // a KV pool on one card, its experts inside the model's weights
  await open("Qwen3.6-35B-A3B");
  await preallocate();
  await shot("pool-inside-one-card");
  await close();
};
