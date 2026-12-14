// With the GPU and a configured model: open a small folder as a chat folder and ask a question that suits two subagents.
// Passes when the reply has at least one "Asked a subagent" row and an answer. E2E_WORK_DIR is created fresh.
const fs = require("node:fs");
const path = require("node:path");

function makeFolder(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(path.join(dir, "billing"), { recursive: true });
  fs.mkdirSync(path.join(dir, "shipping"), { recursive: true });
  fs.writeFileSync(path.join(dir, "billing", "tax.py"), "RATE = 0.19\n\n\ndef tax(amount):\n    return round(amount * RATE, 2)\n");
  fs.writeFileSync(path.join(dir, "billing", "invoice.py"), "from billing.tax import tax\n\n\ndef total(amount):\n    return amount + tax(amount)\n");
  fs.writeFileSync(path.join(dir, "shipping", "zones.py"), 'ZONES = {"north": 7.5, "south": 9.0}\n\n\ndef fee(zone):\n    return ZONES[zone]\n');
}

const typeAndSend = (box, text) => `(() => { const t = document.querySelector("${box} textarea"); t.value = ${JSON.stringify(text)}; t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`;

module.exports = async ({ js, click, until, wait, shot }) => {
  const dir = process.env.E2E_WORK_DIR;
  if (!dir) throw new Error("set E2E_WORK_DIR");
  makeFolder(dir);
  await until(`document.querySelector("#mdl .stx")`, "the model control", 60000);
  if (await js(`document.querySelector("#mdl .stx").textContent === "stopped"`)) {
    await click("#mdl"); await click('[data-op="start"]'); await click('[data-yes="start"]');
  }
  await until(`document.querySelector(".mdl.ready")`, "the model loaded", 600000);
  await js(`document.querySelector('[data-go="chat"]').click()`);
  await until(`document.querySelector(".chat [data-newin]")`, "chat");
  await click(".chat [data-newin]");
  await js(`(() => { const i = document.querySelector(".chat [data-path]"); i.value = ${JSON.stringify(dir)}; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click(".chat [data-openf]");
  await until(`document.querySelector(".chat .wp:not([hidden]) .tree .fr")`, "the folder's files", 20000);
  await js(typeAndSend(".chat .body", "Use the task tool twice in one turn: one subagent finds the tax rate in billing/, the other finds the shipping fee for the south zone in shipping/. Then tell me what an order of 100 shipped south costs in total."));
  await until(`!document.querySelector(".chat .caret") && !document.querySelector(".chat .to.run") && !!document.querySelector(".chat .cm.a .st")`, "the answer", 600000);
  await wait(1000);
  await click(".chat .worked");
  await wait(300);
  await shot("helper-01-done");
  const rows = await js(`[...document.querySelectorAll(".chat .tch")].filter((r) => r.textContent.includes("Asked a subagent")).length`);
  if (!rows) throw new Error("no subagent row");
};
