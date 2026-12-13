// The agent end to end without a GPU, on a stand-in engine (tools/fake-engine) that follows markers in the question:
// streaming and thinking, the title, regenerate, edit and resend, branch, stop and the queued question, a cut-off
// reply, Ctrl+K, a folder with approvals by keyboard (approve, deny, always allow), parallel reads, a helper, Salty's
// tool, and the chat again after a reload.
// Needs: E2E_MANAGER_DATA (the Manager's data folder), E2E_FAKE_ENGINE (the built fake engine), E2E_ENGINE_PORT, E2E_WORK_DIR.
const fs = require("node:fs");
const path = require("node:path");

module.exports = async ({ js, click, until, wait, shot }) => {
  const data = process.env.E2E_MANAGER_DATA, engine = process.env.E2E_FAKE_ENGINE, work = process.env.E2E_WORK_DIR;
  if (!data || !engine || !work) throw new Error("set E2E_MANAGER_DATA, E2E_FAKE_ENGINE and E2E_WORK_DIR");
  const exe = process.platform === "win32" ? "basalt.exe" : "basalt";
  fs.mkdirSync(path.join(data, "engines", "v9.0.1", "bin"), { recursive: true });
  fs.copyFileSync(engine, path.join(data, "engines", "v9.0.1", "bin", exe));
  fs.chmodSync(path.join(data, "engines", "v9.0.1", "bin", exe), 0o755);
  fs.writeFileSync(path.join(data, "engines", "active"), "v9.0.1");
  // the CUDA libraries are already "fetched"
  fs.mkdirSync(path.join(data, "cuda", "13.1.0.3"), { recursive: true });
  fs.writeFileSync(path.join(data, "cuda", "13.1.0.3", ".complete"), "");
  fs.mkdirSync(path.join(data, "models"), { recursive: true });
  const pack = path.join(data, "models", "fake.basalt");
  fs.writeFileSync(pack, "");
  fs.writeFileSync(path.join(data, "basalt_config.json"), JSON.stringify({ models: [{ alias: "fake", model: pack }] }));
  fs.writeFileSync(path.join(data, "manager.json"), JSON.stringify({ engine_port: Number(process.env.E2E_ENGINE_PORT || 18172) }));
  fs.rmSync(work, { recursive: true, force: true });
  fs.mkdirSync(work, { recursive: true });
  fs.writeFileSync(path.join(work, "greet.txt"), "Hello world\n");

  const ask = (box, text) => js(`(() => { const t = document.querySelector("${box} textarea"); t.value = ${JSON.stringify(text)}; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  const key = (box, k) => js(`document.querySelector("${box} textarea").dispatchEvent(new KeyboardEvent("keydown", { key: ${JSON.stringify(k)}, bubbles: true }))`);
  const idle = (box, what) => until(`!document.querySelector("${box} .caret") && !document.querySelector("${box} .cin .btn")?.textContent.includes("Stop")`, what, 30000);
  const lastAnswer = (box) => `[...document.querySelectorAll("${box} .cm.a")].pop()?.textContent || ""`;
  const exists = (f) => fs.existsSync(path.join(work, f));

  await until(`document.querySelector("[data-local], #mdl .stx")`, "the app", 60000);
  if (await js(`!document.querySelector("#mdl .stx")`)) await click("[data-local]");
  await until(`document.querySelector("#mdl .stx")`, "this PC paired", 60000);
  if (await js(`document.querySelector("#mdl .stx").textContent === "stopped"`)) { await click("#mdl"); await click('[data-op="start"]'); await click('[data-yes="start"]'); }
  await until(`document.querySelector(".mdl.ready")`, "the fake model loaded", 60000);
  await js(`document.querySelector('[data-go="chat"]').click()`);
  await until(`document.querySelector(".chat .body textarea")`, "the chat");
  const C = ".chat .body";

  // a plain question streams, thinks (folded), is counted and gets a title
  await ask(C, "hello there");
  await until(`${lastAnswer(C)}.includes("Hello from the fake engine.")`, "the reply");
  await idle(C, "the reply to end");
  await until(`document.querySelector(".chat .cm.a details.think")`, "the folded thought");
  await until(`document.querySelector(".chat .cm.a .st")?.textContent.includes("tokens")`, "the stats");
  await until(`document.querySelector(".chat .list [data-chat]")?.textContent === "Fake engine greeting"`, "the title", 15000);
  await shot("agent-01-reply");

  // regenerate asks again; edit and resend replaces the question and its answer
  await until(`document.querySelector('.chat [data-act="regen"]')`, "the Regenerate button");
  await click('.chat [data-act="regen"]');
  await until(`document.querySelectorAll(".chat .cm.a").length === 1 && ${lastAnswer(C)}.includes("Hello from the fake engine.")`, "the regenerated reply");
  await idle(C, "regenerate to end");
  await until(`document.querySelector('.chat [data-act="edit"]')`, "the Edit button after the reply");
  await click('.chat [data-act="edit"]');
  await js(`document.querySelector(".chat .cm.u.ed textarea").value = "hello again"`);
  await click('.chat [data-act="resend"]');
  await until(`document.querySelector(".chat .cm.u .bb")?.textContent === "hello again"`, "the edited question");
  await idle(C, "the resent reply");
  if (await js(`document.querySelectorAll(".chat .cm.u").length !== 1`)) throw new Error("the edit left the old question");

  // branch from here makes a second chat
  const before = await js(`document.querySelectorAll(".chat .list [data-chat]").length`);
  await click('.chat [data-act="branch"]');
  await until(`document.querySelectorAll(".chat .list [data-chat]").length === ${before + 1}`, "the branched chat");

  // stop keeps the text; a question typed during a reply goes back to the composer when the reply is stopped
  await ask(C, "[slow] count");
  await until(`${lastAnswer(C)}.includes("w3 ")`, "the slow reply to start");
  await js(`(() => { const t = document.querySelector("${C} textarea"); t.value = "next question"; })()`);
  await key(C, "Enter");
  await until(`document.querySelector(".chat .tgl")?.textContent.includes("Sends when this reply ends")`, "the queued note");
  // Escape until the reply says it stopped (the pane may not have heard yet that the reply streams)
  const stoppedNow = `[...document.querySelectorAll(".chat .st")].some((e) => e.textContent === "stopped")`;
  for (let n = 0; n < 10 && !(await js(stoppedNow)); n++) { await key(C, "Escape"); await wait(500); }
  await until(stoppedNow, "stopped");
  await until(`document.querySelector("${C} textarea").value === "next question"`, "the queued question back in the composer");
  if (!(await js(`${lastAnswer(C)}.includes("w3 ")`))) throw new Error("the stopped reply lost its text");
  await shot("agent-02-stopped");
  await js(`document.querySelector("${C} textarea").value = ""`);

  // a reply cut off by the engine says so, with Retry
  await ask(C, "[cut] please");
  await until(`document.querySelector(".chat .err-line")?.textContent.includes("The reply was cut off")`, "the cut-off notice", 20000);

  // Ctrl+K finds a chat by its words
  await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true }))`);
  await until(`document.querySelector(".ksw input")`, "the switcher");
  await js(`(() => { const i = document.querySelector(".ksw input"); i.value = "hello again"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await until(`document.querySelectorAll(".ksw .kr").length >= 2`, "the search hit");
  await js(`document.querySelector(".ksw input").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);

  // a folder: an edit waits for Enter, a denied command does not run, an always-allowed one runs without asking after
  await click(".chat [data-newin]");
  await js(`(() => { const i = document.querySelector(".chat [data-path]"); i.value = ${JSON.stringify(work)}; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click(".chat [data-openf]");
  await until(`document.querySelector(".chat .wp:not([hidden]) .tree .fr")`, "the folder's files", 20000);
  await ask(C, "[edit] greet");
  await until(`document.querySelector(".chat [data-decide][data-approve]")`, "the edit to wait for approval");
  if (fs.readFileSync(path.join(work, "greet.txt"), "utf8") !== "Hello world\n") throw new Error("the edit applied before it was approved");
  await shot("agent-03-approval");
  await key(C, "Enter");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the edit");
  await idle(C, "the edit turn to end");
  if (fs.readFileSync(path.join(work, "greet.txt"), "utf8") !== "Hi world\n") throw new Error("the approved edit did not land");
  await ask(C, "[run] once");
  await until(`document.querySelector(".chat [data-decide][data-approve]")`, "the command to wait");
  await key(C, "Escape");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the denial");
  await idle(C, "the denied turn to end");
  if (exists("ran.txt")) throw new Error("a denied command ran");
  await ask(C, "[run] always");
  await until(`document.querySelector(".chat [data-decide][data-always]")`, "the command to wait again");
  await click(".chat [data-decide][data-always]");
  await until(`exists`.replace("exists", "true") + ` && ${lastAnswer(C)}.includes("All done.")`, "the answer after always");
  await idle(C, "the allowed turn to end");
  if (!exists("ran.txt")) throw new Error("the approved command did not run");
  fs.rmSync(path.join(work, "ran.txt"));
  await ask(C, "[run] third");
  await until(`${lastAnswer(C)}.includes("All done.") && !document.querySelector(".chat [data-decide]")`, "the allowed command to run unasked", 20000);
  await idle(C, "the third turn to end");
  if (!exists("ran.txt")) throw new Error("the allowed command did not run without asking");

  // reads run together; a helper reports back
  await ask(C, "[reads] look");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the reads");
  await idle(C, "the reads turn to end");
  await ask(C, "[task] find");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the helper's turn");
  await idle(C, "the helper turn to end");
  await until(`[...document.querySelectorAll(".chat .cm.a")].pop().querySelector(".worked")`, "the Worked row");
  await js(`[...document.querySelectorAll(".chat .cm.a")].pop().querySelector(".worked").click()`);
  await until(`[...document.querySelectorAll(".chat .tch")].some((r) => r.textContent.includes("Asked a helper") && r.textContent.includes("1 step"))`, "the helper's row");
  await shot("agent-04-helper");

  // Salty reads the machine's state through its tool
  await click("[data-salty]");
  await until(`document.querySelector("#drawer textarea")`, "the Salty drawer");
  await ask("#drawer", "[salty] what is running?");
  await until(`${lastAnswer("#drawer")}.includes("All done.")`, "Salty's answer");
  await idle("#drawer", "Salty to end");
  await until(`[...document.querySelectorAll("#drawer .tch")].some((r) => r.textContent.includes("live_state"))`, "Salty's live_state row").catch(async () => {
    await js(`document.querySelector("#drawer .worked")?.click()`);
    await until(`[...document.querySelectorAll("#drawer .tch")].some((r) => r.textContent.includes("live_state"))`, "Salty's live_state row");
  });
  await shot("agent-05-salty");
  await click("[data-sclose]");

  // after a reload the chat is there with its rows
  await js("location.reload()");
  await until(`document.querySelector("#mdl .stx")`, "the app again", 30000);
  await js(`document.querySelector('[data-go="chat"]').click()`);
  await until(`document.querySelector(".chat .list [data-chat]")`, "the saved chats", 20000);
  await click(".chat .list [data-chat]");
  await until(`document.querySelectorAll(".chat .cm").length > 0`, "the saved chat's messages", 20000);
  await shot("agent-06-reopened");
  await click("#mdl"); await click('[data-op="stop"]'); await click('[data-yes="stop"]');
  await until(`document.querySelector("#mdl .stx").textContent === "stopped"`, "the engine stopped", 60000);
};
