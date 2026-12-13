// Coding in a folder on the stand-in engine: tool steps render as rows, Ask holds an edit in a card docked above the
// composer until Allow once (the field waits meanwhile), a command is denied with a reason and then allowed always,
// Auto applies at once, Changes shows the diff, and Commit makes a real commit in the (temporary) git repository.
// Needs the same variables as plan-agent.cjs; E2E_WORK_DIR becomes a fresh repository.
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const { work } = require("./fake-setup.cjs").prepare();
  const { ask, idle, lastAnswer, exists, goTo } = require("./fake-setup.cjs").drivers({ js, click, until, wait }, work);
  const git = (...a) => execFileSync("git", a, { cwd: work, encoding: "utf8" });
  git("init", "-q", "-b", "main"); git("config", "user.name", "E2E"); git("config", "user.email", "e2e@example.com");
  git("add", "-A"); git("commit", "-qm", "greet");
  const read = (f) => fs.readFileSync(path.join(work, f), "utf8");
  const C = "#view .chatv";

  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "chat");
  await until(`document.querySelector("${C} .pick [data-start]")`, "Start in the chat", 30000);
  await click(`${C} .pick [data-start]`);
  await until(`document.querySelector("#machine .hs.ready")`, "the engine ready", 90000);
  // every chat works in a folder: nothing sends until one is picked
  await until(`document.querySelector("${C} .pick [data-pickf-other]")`, "the folder picker", 20000);
  const gate = await js(`(() => { const t = document.querySelector("${C} textarea"); return { off: t.disabled, says: t.placeholder, send: document.querySelector("${C} .send").disabled, h: document.querySelector("${C} .pick h2").textContent }; })()`);
  if (!gate.off || !gate.send || gate.says !== "Pick a folder to start" || gate.h !== "What are we working on?") throw new Error(`the composer is not waiting for a folder: ${JSON.stringify(gate)}`);
  await js(`(() => { const t = document.querySelector("${C} textarea"); t.value = "hello"; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  await wait(500);
  if (await js(`!!document.querySelector("${C} .msg")`)) throw new Error("a message went out before a folder was picked");
  await shot("folder-01-picker");
  await click(`${C} [data-pickf-other]`);
  await until(`document.querySelector(".dlg-back .fp .fp-side [data-go]")`, "our folder picker", 20000);
  if ((await js(`document.querySelector(".dlg-back .fp h3").textContent`)) !== "Pick a folder to work in") throw new Error("not the chat's folder picker");
  if ((await js(`document.querySelector(".dlg-back .fp [data-ok]").textContent`)) !== "Use this folder") throw new Error("the picker's button is not Use this folder");
  await wait(600);
  await js(`document.querySelector("#toast").innerHTML = ""`);
  await shot("folderpick-01-open");
  await goTo(work);
  await until(`!document.querySelector(".dlg-back .fp [data-ok]").disabled`, "Use this folder ready", 10000);
  await shot("folderpick-02-folder");
  await click(".dlg-back .fp [data-ok]");
  await until(`document.querySelector("${C} .fold[aria-current=true]") && !document.querySelector("${C} textarea").disabled`, "the folder picked", 20000);
  if (await js(`document.querySelector("#ttl .in")?.textContent !== ${JSON.stringify(require("node:path").basename(work))}`)) throw new Error("the title bar does not name the folder");
  await shot("folder-02-picked");
  await click('[data-p="files"]');
  await until(`document.querySelector("#p-files .trow")`, "the folder's files", 20000);
  await click('#tools [data-p="files"]');

  // Ask: the edit waits in the card above the composer, its step says so, and the file is untouched until Allow once
  const card = `${C} .dock .pcard:not(.later)`;
  await until(`document.querySelector("${C} [data-mode]")?.textContent.includes("Ask for edits")`, "Ask mode");
  await ask(C, "[edit] say hi");
  await until(`document.querySelector("${card} [data-allow=once]")`, "the edit waiting in the docked card", 20000);
  await until(`[...document.querySelectorAll("${C} .srow em.wait")].some((e) => e.textContent === "Waiting for you")`, "Waiting for you on the step");
  if (!(await js(`[...document.querySelectorAll("${C} .srow")].some((r) => r.textContent.startsWith("Edit greet.txt"))`))) throw new Error("the waiting step is not in the pending form");
  // the step waiting on the person stays out of the fold, under it
  if (!(await js(`(() => { const m = [...document.querySelectorAll("${C} .msg.a")].pop(); const row = [...m.querySelectorAll(".srow")].find((r) => r.textContent.startsWith("Edit greet.txt")); return !row.closest(".steps") && m.querySelectorAll(".steps").length === 1 && !!row.closest(".msg.a > .st"); })()`))) throw new Error("the waiting step is not under the fold");
  if (await js(`!!document.querySelector(".dlg")`)) throw new Error("an approval opened the dialog");
  if (!(await js(`document.querySelector("${card} .phead").textContent.includes("Wants to change a file") && !!document.querySelector("${card} .diff .a")`))) throw new Error("the card has no title or diff");
  if (!(await js(`document.querySelector("${C} textarea").disabled && document.querySelector("${C} textarea").placeholder === "Answer the request above first"`))) throw new Error("the field takes questions while a card waits");
  if (await js(`!!document.querySelector("${C} .thread .pcard")`)) throw new Error("a card in the transcript");
  await wait(800);
  if (read("greet.txt") !== "Hello world\n") throw new Error("Ask applied the edit before Allow once");
  await shot("coding-01-edit-waiting");
  await click(`${card} [data-allow=once]`);
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the edit", 20000);
  await idle(C, "the edit turn to end");
  // the folder is fixed now: the picker is gone and the title bar reads the title, then the folder
  if (await js(`!!document.querySelector("${C} .pick, ${C} .gate:not([hidden])")`)) throw new Error("the folder picker is still offered after the first message");
  await shot("folder-03-topbar", ".top", 0);
  if (read("greet.txt") !== "Hi world\n") throw new Error(`the applied edit did not land: ${read("greet.txt")}`);
  if (!(await js(`document.querySelector("${C} .dock").hidden && !document.querySelector("${C} textarea").disabled`))) throw new Error("the card stayed after its answer");
  // the finished turn folds its steps into one line above the answer
  const lastMsg = `[...document.querySelectorAll("${C} .msg.a")].pop()`;
  if (!(await js(`${lastMsg}.firstElementChild.classList.contains("steps") && !${lastMsg}.querySelector(".steps.open") && /^Worked for \\d+ s · 3 steps$/.test(${lastMsg}.querySelector(".ghead").textContent)`))) throw new Error("the finished steps are not one folded line on top");
  await shot("coding-02a-folded");
  await js(`${lastMsg}.querySelector(".ghead").click()`);
  await until(`${lastMsg}.querySelector(".steps.open .srow")`, "the steps opened");
  await shot("coding-02-edit-applied");
  // the applied edit opened its file in Files by itself, in the code viewer
  await until(`document.querySelector("#p-files.on .code")?.textContent.includes("Hi world")`, "greet.txt opened in Files after the edit", 10000);
  if (await js(`!document.querySelector("#p-files .fpath")?.textContent.endsWith("greet.txt")`)) throw new Error("Files shows another file after the edit");
  await until(`!document.querySelector("#toast .toast")`, "the toast to clear", 15000);
  await shot("autoopen-text");
  await click('#tools [data-p="files"]');

  // a command: Deny asks for a reason in the card, and the step says Denied
  await ask(C, "[cmd] say hello");
  await until(`document.querySelector("${card} [data-allow=always]")`, "the command waiting with Allow always", 20000);
  if (!(await js(`document.querySelector("${card} .phead").textContent.includes("Wants to run a command") && document.querySelector("${card} .term").textContent === "echo hello there" && document.querySelector("${card} [data-prefix]").value === "echo hello"`))) throw new Error("the command card is missing its command or prefix");
  await shot("coding-02b-command-waiting");
  await click(`${card} [data-allow=deny]`);
  await until(`document.querySelector("${card} [data-reason]")`, "the reason field");
  await js(`document.querySelector("${card} [data-reason]").value = "not now"`);
  await shot("coding-02c-deny-reason");
  await click(`${card} [data-allow=send]`);
  await idle(C, "the denied turn to end");
  await js(`(() => { const m = ${lastMsg}; if (!m.querySelector(".steps.open")) m.querySelector(".ghead").click(); })()`);
  await until(`[...${lastMsg}.querySelectorAll(".srow.denied")].some((e) => e.textContent.startsWith("Denied: run echo hello there"))`, "Denied on the step");
  // Allow always: the next run of a command with that start goes without asking
  await ask(C, "[cmd] say hello");
  await until(`document.querySelector("${card} [data-allow=always]")`, "the command waiting again", 20000);
  await click(`${card} [data-allow=always]`);
  await idle(C, "the allowed turn to end");
  await ask(C, "[cmd] say hello");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the allowed command", 20000);
  await idle(C, "the third command turn to end");
  if (await js(`!document.querySelector("${C} .dock").hidden`)) throw new Error("an allowed command asked again");

  // Auto: the next change lands without asking
  await click(`${C} [data-mode]`);
  await click(`${C} [data-m="auto"]`);
  // an image written in Auto opens in Files as a picture, with no click
  await ask(C, "[img] draw a logo");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the image", 20000);
  await idle(C, "the image turn to end");
  await until(`document.querySelector("#p-files.on .imgv img")?.naturalWidth > 0`, "the written SVG open in Files as a picture", 10000);
  await shot("autoopen-image");
  // Salty open: a write leaves him on screen and Files stays unopened
  await click('[data-p="salty"]');
  await until(`document.querySelector("#drawer.on") && !document.querySelector("#p-files.on")`, "Salty in the panel");
  await ask(C, "[create] a file");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the creation", 20000);
  await idle(C, "the creation turn to end");
  if (await js(`!!document.querySelector(".dlg") || !document.querySelector("${C} .dock").hidden`)) throw new Error("Auto asked first");
  if (!exists("fresh.txt")) throw new Error("Auto did not create the file");
  await js(`(() => { const m = ${lastMsg}; if (!m.querySelector(".steps.open")) m.querySelector(".ghead").click(); })()`);
  if (!(await js(`[...document.querySelectorAll("${C} .srow")].some((r) => r.textContent.startsWith("Wrote fresh.txt"))`))) throw new Error("the new file's step does not read Wrote");
  if (await js(`!document.querySelector("#drawer.on") || !!document.querySelector("#p-files.on")`)) throw new Error("a write took the panel from Salty");
  await shot("autoopen-salty-kept");
  await shot("coding-03-auto");

  // Changes: both files, with a coloured diff; Commit writes a real commit
  await click('[data-p="changes"]');
  await until(`document.querySelectorAll("#p-changes [data-cf]").length === 3`, "three changed files", 20000);
  await js(`[...document.querySelectorAll("#p-changes [data-cf]")].find((b) => b.textContent.includes("greet.txt")).click()`);
  await until(`document.querySelector("#p-changes .diff .a") && document.querySelector("#p-changes .diff .d")`, "the coloured diff");
  await until(`document.querySelector("#p-changes [data-msg]")?.value.length > 0`, "the drafted commit message", 20000);
  await shot("coding-04-changes");
  await click("#p-changes [data-commit]");
  await until(`document.querySelector("#p-changes .okcard")`, "Committed", 20000);
  const log = git("log", "--oneline");
  if (log.trim().split("\n").length !== 2) throw new Error(`no new commit: ${log}`);
  if (git("status", "--porcelain").trim()) throw new Error("the commit left changes behind");
  console.log(`recorded commit ${log.split("\n")[0]}`);
  await shot("coding-05-committed");

  // view_image: the model writes a picture, then looks at it. The step reads View/Viewed and unfolds to a thumbnail, and
  // what the model got after the tool message is the picture as an image part (the stand-in engine says it saw one)
  await click('#tools [data-p="changes"]');
  await ask(C, "[img] draw a logo");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the logo written", 20000);
  await idle(C, "the logo turn to end");
  if (!exists("logo.svg")) throw new Error("the logo was not written");
  await ask(C, "[view] look at the logo");
  await until(`${lastAnswer(C)}.includes("I can see the image: an orange hexagon.")`, "the answer after looking", 20000);
  await idle(C, "the viewing turn to end");
  await js(`(() => { const m = ${lastMsg}; if (!m.querySelector(".steps.open")) m.querySelector(".ghead").click(); })()`);
  await until(`[...${lastMsg}.querySelectorAll(".srow")].some((e) => e.textContent.startsWith("Viewed logo.svg"))`, "Viewed logo.svg on the step");
  await js(`[...${lastMsg}.querySelectorAll(".srow")].find((e) => e.textContent.startsWith("Viewed logo.svg")).click()`);
  await until(`${lastMsg}.querySelector(".thumb img")?.naturalWidth > 0`, "the thumbnail of the image");
  const note = await js(`[...${lastMsg}.querySelectorAll(".srow")].find((e) => e.textContent.startsWith("Viewed logo.svg")).querySelector("em").textContent`);
  if (note !== "256\u00d7256") throw new Error(`the step does not note the size: ${note}`);
  await shot("viewimage-01-step");
  await shot("viewimage-02-thumb", `${C} .thumb`, 140);
};
