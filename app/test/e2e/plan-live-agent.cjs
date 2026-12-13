// The agent on the real engine and a real model, in a scratch Manager data folder pinned to one card:
// a streamed chat with a title, a folder where the model reads and edits (approved by Enter), stop, Salty with its tools.
// Needs: E2E_MANAGER_DATA, E2E_ENGINE_DIR (an engine's folder with `basalt`), E2E_PACK (the model file), E2E_ENGINE_PORT,
// E2E_WORK_DIR, E2E_CACHE_DIR; CUDA_VISIBLE_DEVICES set for the whole run.
const fs = require("node:fs");
const path = require("node:path");

module.exports = async ({ js, click, until, wait, shot }) => {
  const data = process.env.E2E_MANAGER_DATA, work = process.env.E2E_WORK_DIR;
  const tag = "v0.7.3", bin = path.join(data, "engines", tag, "bin");
  fs.mkdirSync(bin, { recursive: true });
  for (const f of fs.readdirSync(process.env.E2E_ENGINE_DIR)) fs.symlinkSync(path.join(process.env.E2E_ENGINE_DIR, f), path.join(bin, f));
  fs.writeFileSync(path.join(data, "engines", "active"), tag);
  fs.mkdirSync(path.join(data, "cuda", "13.1.0.3"), { recursive: true });
  fs.writeFileSync(path.join(data, "cuda", "13.1.0.3", ".complete"), "");
  fs.mkdirSync(path.join(data, "models"), { recursive: true });
  fs.writeFileSync(path.join(data, "basalt_config.json"), JSON.stringify({
    engine: { "conversation-cache-dir": process.env.E2E_CACHE_DIR, "vram-reserve-mib": 500 },
    models: [{ alias: "qwen4", model: process.env.E2E_PACK, gpu: "0", kv: "int8", "max-context": 32768, "ple-io": "ram", "max-running": 2 }],
  }));
  fs.writeFileSync(path.join(data, "manager.json"), JSON.stringify({ engine_port: Number(process.env.E2E_ENGINE_PORT) }));
  fs.rmSync(work, { recursive: true, force: true });
  fs.mkdirSync(work, { recursive: true });
  fs.writeFileSync(path.join(work, "greet.txt"), "Hello world\n");

  const ask = (box, text) => js(`(() => { const t = document.querySelector("${box} textarea"); t.value = ${JSON.stringify(text)}; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  const done = (box, what, ms = 300000) => until(`!document.querySelector("${box} .caret") && !document.querySelector("${box} [data-decide]") && document.querySelector("${box} .cm.a")`, what, ms);
  const C = ".chat .body";

  await until(`document.querySelector("[data-local], #mdl .stx")`, "the app", 60000);
  if (await js(`!document.querySelector("#mdl .stx")`)) await click("[data-local]");
  await until(`document.querySelector("#mdl .stx")`, "this PC paired", 60000);
  if (await js(`document.querySelector("#mdl .stx").textContent === "stopped"`)) { await click("#mdl"); await click('[data-op="start"]'); await click('[data-yes="start"]'); }
  await until(`document.querySelector(".mdl.ready")`, "the model loaded", 600000);
  await js(`document.querySelector('[data-go="chat"]').click()`);
  await until(`document.querySelector(".chat .body textarea")`, "the chat");

  await ask(C, "In two short sentences, what is basalt?");
  await until(`document.querySelector(".chat .caret")`, "the reply streaming", 60000);
  await shot("live-01-streaming");
  await done(C, "the reply", 180000);
  await until(`document.querySelector(".chat .st")?.textContent.includes("tok/s")`, "the speed line");
  await until(`document.querySelector(".chat .list [data-chat]")?.textContent !== "New chat" && !/^In two short/.test(document.querySelector(".chat .list [data-chat]").textContent)`, "a model-written title", 60000);
  await shot("live-02-titled");

  await click(".chat [data-newin]");
  await js(`(() => { const i = document.querySelector(".chat [data-path]"); i.value = ${JSON.stringify(work)}; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click(".chat [data-openf]");
  await until(`document.querySelector(".chat .wp:not([hidden]) .tree .fr")`, "the folder's files", 20000);
  await ask(C, "Read greet.txt, then change the word Hello to Goodbye in it using the edit tool.");
  await until(`document.querySelector(".chat [data-decide][data-approve]")`, "the edit to wait for approval", 240000);
  if (fs.readFileSync(path.join(work, "greet.txt"), "utf8") !== "Hello world\n") throw new Error("the edit applied before approval");
  await shot("live-03-approval");
  await js(`document.querySelector("${C} textarea").dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }))`);
  await done(C, "the turn after the edit", 240000);
  if (!fs.readFileSync(path.join(work, "greet.txt"), "utf8").startsWith("Goodbye")) throw new Error("the approved edit did not land: " + fs.readFileSync(path.join(work, "greet.txt"), "utf8"));
  await shot("live-04-edited");

  // stop a long reply with Escape; what it wrote stays
  await ask(C, "Write a 600-word story about a lighthouse keeper.");
  await until(`document.querySelector(".chat .caret")`, "the story streaming", 60000);
  await wait(4000);
  for (let n = 0; n < 8 && !(await js(`[...document.querySelectorAll(".chat .st")].some((e) => e.textContent === "stopped")`)); n++) {
    await js(`document.querySelector("${C} textarea").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
    await wait(700);
  }
  await until(`[...document.querySelectorAll(".chat .st")].some((e) => e.textContent === "stopped")`, "the stopped story");
  await shot("live-05-stopped");

  await click("[data-salty]");
  await ask("#drawer", "Which model is loaded right now and how much context does it have?");
  await until(`document.querySelector("#drawer .worked, #drawer .caret")`, "Salty working", 60000);
  await done("#drawer", "Salty's answer", 300000);
  await shot("live-06-salty");
  await click("[data-sclose]");

  await click("#mdl"); await click('[data-op="stop"]'); await click('[data-yes="stop"]');
  await until(`document.querySelector("#mdl .stx").textContent === "stopped"`, "the engine stopped", 60000);
};
