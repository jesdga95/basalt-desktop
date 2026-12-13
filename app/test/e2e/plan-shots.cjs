// The app's screens beside the prototype's (shots/app-proto), on the stand-in engine with a real-looking model and two
// cards: new chat, conversation, tool steps, an edit waiting (the card docked above the composer), the edit applied, the Explorer,
// Git changes, Salty, the server menu, the mode and thinking pickers, Models (and a model's settings), Engine, Settings.
// Needs the same variables as plan-agent.cjs.
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const { data, work } = require("./fake-setup.cjs").prepare();
  // the catalog and the community runs the engine release ships, under the stand-in engine
  const docs = path.join(data, "engines", "v9.0.1", "docs");
  fs.mkdirSync(path.join(docs, "models"), { recursive: true });
  fs.copyFileSync(path.join(__dirname, "fake-engine-docs", "models.json"), path.join(docs, "models", "models.json"));
  fs.cpSync(path.join(__dirname, "../../../manager/src/testdata/runs"), path.join(docs, "community", "runs"), { recursive: true });
  const pack = path.join(data, "models", "Qwen4-35B-A3B-NVFP4.basalt");
  fs.writeFileSync(pack, "");
  fs.writeFileSync(path.join(data, "basalt_config.json"), JSON.stringify({ models: [{ alias: "qwen4", model: pack, "max-context": 131072, kv: "int8", gpu: "0,1" }] }, null, 2));
  const git = (...a) => execFileSync("git", a, { cwd: work });
  git("init", "-q", "-b", "main"); git("config", "user.name", "E2E"); git("config", "user.email", "e2e@example.com"); git("add", "-A"); git("commit", "-qm", "greet");
  const { ask, idle, lastAnswer } = require("./fake-setup.cjs").drivers({ js, click, until, wait }, work);
  const C = "#view .chatv";
  const nav = (p) => require("./onb.cjs").nav(h, p);

  await require("./onb.cjs").pairBox(h);
  await nav("chat");
  await until(`document.querySelector("${C} .hello [data-start]")`, "Start in the chat", 30000);
  await click(`${C} .hello [data-start]`);
  await until(`document.querySelector("#machine .hs.ready")`, "the engine ready", 90000);
  await wait(800);
  await shot("app-empty");
  await click(`${C} [data-mode]`); await wait(200); await shot("app-pop-mode"); await click(`${C} [data-mode]`);
  await click(`${C} [data-think]`); await wait(200); await shot("app-pop-thinking"); await click(`${C} [data-think]`);

  // a conversation, with a few requests for the Engine page's sparklines
  for (const q of ["What is a basalt column?", "[fast] tell me more", "[diff] show me"]) {
    await ask(C, q);
    await until(`${lastAnswer(C)}.length > 20 && !document.querySelector("${C} .send.stop")`, "the reply", 60000);
    await idle(C, "the reply to end");
  }
  await shot("app-chat");

  // a new chat in a folder: tool steps, an edit waiting, the edit applied
  await nav("chat");
  await click('[data-p="files"]');
  await click("#p-files [data-openf]");
  await until(`document.querySelector("#p-files .trow")`, "the folder's files", 20000);
  await wait(300);
  await shot("app-p-files");
  await click("#p-files [data-x]");
  await ask(C, "[reads] look around");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the reads", 20000);
  await idle(C, "the reads to end");
  await shot("app-tools");
  await ask(C, "[edit] say hi");
  await until(`document.querySelector("${C} .dock [data-allow=once]")`, "the edit waiting", 20000);
  await wait(300);
  await shot("app-approve");
  await click(`${C} .dock [data-allow=once]`);
  await until(`${lastAnswer(C)}.includes("All done.")`, "the edit applied", 20000);
  await idle(C, "the edit to end");
  await shot("app-done");
  await click('[data-p="changes"]');
  await until(`document.querySelector("#p-changes [data-cf]")`, "the changed file", 20000);
  await click("#p-changes [data-cf]");
  await until(`document.querySelector("#p-changes .diff .a")`, "the diff");
  await until(`document.querySelector("#p-changes [data-msg]")?.value.length > 0`, "the commit message", 20000);
  await shot("app-p-changes");
  await click('[data-p="salty"]');
  await until(`document.querySelector("#drawer.on .sconv textarea")`, "Salty's panel");
  await wait(300);
  await shot("app-p-salty");
  await click('[data-p="salty"]');

  await click("#machine");
  await until(`document.querySelector("#mmenu:not([hidden])")`, "the server menu");
  await shot("app-menu");
  await click("#machine");

  for (const v of ["models", "engine", "settings"]) {
    await nav(v);
    await wait(1500);
    await shot(`app-v-${v}`);
  }
  await nav("models");
  await until(`document.querySelector("[data-msettings]")`, "a model's settings cog", 20000);
  await click("[data-msettings]");
  await until(`document.querySelector(".dlg input[name=ctx]")`, "the model's settings");
  await shot("app-model-settings");
  await click(".dlg [data-dno]");
};
