// With the GPU and a configured model: open a small git repository as a chat folder, ask the model to fix a failing
// test, approve its edit and its test run, commit from the git panel, and find the chat again after a reload.
// E2E_WORK_DIR is created fresh (a repository with one bug).
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

function makeRepo(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, "greet.py"), 'def greet(name):\n    return "Hello, " + name + "?"\n');
  fs.writeFileSync(path.join(dir, "test_greet.py"), 'import unittest\nfrom greet import greet\n\n\nclass T(unittest.TestCase):\n    def test_greet(self):\n        self.assertEqual(greet("Basalt"), "Hello, Basalt!")\n\n\nif __name__ == "__main__":\n    unittest.main()\n');
  const git = (...a) => execFileSync("git", a, { cwd: dir });
  git("init", "-q", "-b", "main"); git("config", "user.name", "Demo"); git("config", "user.email", "demo@example.com");
  git("add", "-A"); git("commit", "-qm", "greet and its test");
}

const typeAndSend = (box, text) => `(() => { const t = document.querySelector("${box} textarea"); t.value = ${JSON.stringify(text)}; t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`;

module.exports = async ({ js, click, until, wait, shot }) => {
  const dir = process.env.E2E_WORK_DIR;
  if (!dir) throw new Error("set E2E_WORK_DIR");
  makeRepo(dir);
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
  await js(typeAndSend(".chat .body", "The test in this folder fails. Find out why, fix greet.py, then run the tests with: python3 -m unittest -v"));
  let shotApproval = false, approvals = 0;
  const end = Date.now() + 600000;
  while (Date.now() < end) {
    if (await js(`!!document.querySelector(".chat [data-decide][data-approve]")`)) {
      if (!shotApproval) { await wait(500); await shot("work-01-approval"); shotApproval = true; }
      await click(".chat [data-decide][data-approve]"); approvals++;
    }
    if (await js(`!document.querySelector(".chat .caret") && !document.querySelector(".chat .to.run") && !!document.querySelector(".chat .cm.a .st")`)) break;
    await wait(300);
  }
  if (!approvals) throw new Error("the model made no change to approve");
  await wait(1500);
  await shot("work-02-done");
  await until(`document.querySelector(".chat .wp .gr")`, "the change in the git panel", 20000);
  await click(".chat .wp .gr");
  await until(`document.querySelector(".chat .wp .cc pre")`, "the diff", 10000);
  await js(`(() => { const t = document.querySelector(".chat .wp [data-msg]"); t.value = "greet: end with an exclamation mark"; t.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await shot("work-03-diff");
  await click(".chat .wp [data-commit]");
  await until(`[...document.querySelectorAll(".chat .wp .note")].some((n) => n.textContent.startsWith("Committed"))`, "the commit", 20000);
  await shot("work-04-committed");
  const log = execFileSync("git", ["log", "--oneline", "-1"], { cwd: dir }).toString();
  if (!log.includes("exclamation")) throw new Error(`the commit is not in git: ${log}`);
  await js("location.reload()");
  await until(`document.querySelector("#mdl .stx")`, "the app again", 30000);
  await js(`document.querySelector('[data-go="chat"]').click()`);
  await until(`document.querySelector(".chat .list [data-chat]")`, "the saved chat", 20000);
  await click(".chat .list [data-chat]");
  await until(`document.querySelectorAll(".chat .tch").length > 0`, "the saved chat's tool rows", 20000);
  await wait(800);
  await shot("work-05-reopened");
  await click("#mdl"); await click('[data-op="stop"]'); await click('[data-yes="stop"]');
  await until(`document.querySelector("#mdl .stx").textContent === "stopped"`, "the engine stopped", 60000);
};
