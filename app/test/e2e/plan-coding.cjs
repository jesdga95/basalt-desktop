// Coding in a folder on the stand-in engine: tool steps render as rows, Ask holds an edit in the dialog until Apply,
// Auto applies at once, Changes shows the diff, and Commit makes a real commit in the (temporary) git repository.
// Needs the same variables as plan-agent.cjs; E2E_WORK_DIR becomes a fresh repository.
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const { work } = require("./fake-setup.cjs").prepare();
  const { ask, idle, lastAnswer, exists } = require("./fake-setup.cjs").drivers({ js, click, until, wait }, work);
  const git = (...a) => execFileSync("git", a, { cwd: work, encoding: "utf8" });
  git("init", "-q", "-b", "main"); git("config", "user.name", "E2E"); git("config", "user.email", "e2e@example.com");
  git("add", "-A"); git("commit", "-qm", "greet");
  const read = (f) => fs.readFileSync(path.join(work, f), "utf8");
  const C = "#view .chatv";

  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "chat");
  await until(`document.querySelector("${C} .hello [data-start]")`, "Start in the chat", 30000);
  await click(`${C} .hello [data-start]`);
  await until(`document.querySelector("#machine .hs.ready")`, "the engine ready", 90000);
  await click('[data-p="files"]');
  await click("#p-files [data-openf]");
  await until(`document.querySelector("#p-files .trow")`, "the folder's files", 20000);
  await click("#p-files [data-x]");

  // Ask: the edit waits in the dialog, its step says so, and the file is untouched until Apply
  await until(`document.querySelector("${C} [data-mode]")?.textContent.includes("Ask for edits")`, "Ask mode");
  await ask(C, "[edit] say hi");
  await until(`document.querySelector(".dlg [data-dyes]")`, "the edit waiting in the dialog", 20000);
  await until(`[...document.querySelectorAll("${C} .srow em.wait")].some((e) => e.textContent === "Waiting for you")`, "Waiting for you on the step");
  await wait(800);
  if (read("greet.txt") !== "Hello world\n") throw new Error("Ask applied the edit before Apply");
  await shot("coding-01-edit-waiting");
  await click(".dlg [data-dyes]");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the edit", 20000);
  await idle(C, "the edit turn to end");
  if (read("greet.txt") !== "Hi world\n") throw new Error(`the applied edit did not land: ${read("greet.txt")}`);
  if (!(await js(`document.querySelectorAll("${C} .srow").length >= 1`))) throw new Error("no tool step rows");
  await shot("coding-02-edit-applied");

  // Auto: the next change lands without asking
  await click(`${C} [data-mode]`);
  await click(`${C} [data-m="auto"]`);
  await ask(C, "[create] a file");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the creation", 20000);
  await idle(C, "the creation turn to end");
  if (await js(`!!document.querySelector(".dlg")`)) throw new Error("Auto asked first");
  if (!exists("fresh.txt")) throw new Error("Auto did not create the file");
  await shot("coding-03-auto");

  // Changes: both files, with a coloured diff; Commit writes a real commit
  await click('[data-p="changes"]');
  await until(`document.querySelectorAll("#p-changes [data-cf]").length === 2`, "two changed files", 20000);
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
};
