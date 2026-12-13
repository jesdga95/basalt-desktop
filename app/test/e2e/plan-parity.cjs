// The rest of the chat's friction fixes (ux-log.md), end to end on the stand-in engine: the chat with the engine stopped
// (Start in place, a question typed while the model loads goes by itself), Salty's book mode, a coloured diff, a dropped
// file, leaving a chat while it streams, an edit that creates a file (waiting for you, no red error row).
// Needs the same variables as plan-agent.cjs.
const fs = require("node:fs");
const path = require("node:path");

module.exports = async ({ js, click, until, wait, shot }) => {
  const { work } = require("./fake-setup.cjs").prepare();
  const { ask, idle, lastAnswer, exists } = require("./fake-setup.cjs").drivers({ js, click, until, wait }, work);
  const C = ".chat .body";

  await until(`document.querySelector("[data-local], #mdl .stx")`, "the app", 60000);
  if (await js(`!document.querySelector("#mdl .stx")`)) await click("[data-local]");
  await until(`document.querySelector("#mdl .stx")`, "this PC paired", 60000);
  await until(`document.querySelector("#mdl .stx").textContent === "stopped"`, "the engine stopped", 30000);
  await js(`document.querySelector('[data-go="chat"]').click()`);

  // 35: stopped engine, a Start button in the chat itself
  await until(`document.querySelector(".chat .empty [data-start]")`, "Start the engine in the chat");
  if (!(await js(`document.querySelector(".chat .empty h2").textContent === "The engine is not running"`))) throw new Error("no 'The engine is not running'");
  // 26: Salty's book mode has no Thinking toggle and says where its answers come from
  await click("[data-salty]");
  await until(`document.querySelector("#drawer textarea")`, "the Salty drawer");
  await until(`document.querySelector("#drawer .tgl")?.textContent.includes("Answers come from Basalt's docs")`, "book mode's line");
  if (await js(`!!document.querySelector("#drawer [data-think]")`)) throw new Error("book mode shows a Thinking toggle");
  await shot("parity-01-book-mode");
  await click("[data-sclose]");
  // 32: a question typed before the model is loaded goes by itself once it is
  await until(`document.querySelector(".chat .empty [data-start]")`, "Start in the chat again, after the drawer closed");
  await click(".chat .empty [data-start]");
  await until(`document.querySelector(".mdl.busy, .mdl.ready")`, "the engine starting", 60000);
  await ask(C, "hello there");
  await until(`${lastAnswer(C)}.includes("Hello from the fake engine.")`, "the question that waited for the model", 90000);
  await idle(C, "the reply to end");

  // 11 and 14: a diff is coloured, Copy takes the plain text; the thought stays folded
  await ask(C, "[diff] show me");
  await until(`document.querySelector(".chat .cm.a pre[data-raw] .add") && document.querySelector(".chat .cm.a pre[data-raw] .del")`, "the coloured diff");
  await idle(C, "the diff reply to end");
  if (await js(`!!document.querySelector(".chat details.think[open]")`)) throw new Error("a thought opened by itself");
  await shot("parity-02-diff");

  // 5: a dropped file goes with the question as a chip, and stays on the question
  await js(`(() => { const dt = new DataTransfer(); dt.items.add(new File(["a note about basalt\\n"], "notes.txt", { type: "text/plain" })); document.querySelector(".chat .cin").dispatchEvent(new DragEvent("drop", { dataTransfer: dt, bubbles: true, cancelable: true })); })()`);
  await until(`document.querySelector(".chat .att:not([hidden]) .af")?.textContent.includes("notes.txt")`, "the attachment chip");
  await ask(C, "what is in it");
  await until(`[...document.querySelectorAll(".chat .cm.u")].pop()?.querySelector(".afs .af")?.textContent.includes("notes.txt")`, "the chip on the question");
  await idle(C, "the file reply to end");

  // 10: opening another chat while a reply streams stops it and keeps what it wrote
  const first = await js(`document.querySelectorAll(".chat .list [data-chat]").length`);
  await ask(C, "[slow] count");
  await until(`${lastAnswer(C)}.includes("w3 ")`, "the slow reply to start");
  await click(".chat [data-new]");
  await until(`document.querySelectorAll(".chat .cm").length === 0`, "a fresh chat");
  await until(`document.querySelectorAll(".chat .list [data-chat]").length >= ${first}`, "the list");
  await js(`document.querySelectorAll(".chat .list [data-chat]")[0].click()`);
  await until(`document.querySelectorAll(".chat .cm").length > 0`, "the chat again");
  await until(`[...document.querySelectorAll(".chat .st")].some((e) => e.textContent === "stopped") && ${lastAnswer(C)}.includes("w3 ")`, "the stopped reply kept its text");

  // 33 and 17: an edit that creates a file waits for the user (no empty bubble, no red row), then lands without an error
  await click(".chat [data-newin]");
  await js(`(() => { const i = document.querySelector(".chat [data-path]"); i.value = ${JSON.stringify(work)}; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click(".chat [data-openf]");
  await until(`document.querySelector(".chat .wp:not([hidden]) .tree .fr")`, "the folder's files", 20000);
  await ask(C, "[create] a file");
  await until(`document.querySelector(".chat [data-decide][data-approve]")`, "the creation to wait");
  if (!(await js(`[...document.querySelectorAll(".chat .tch")].some((r) => r.textContent.includes("waiting for you"))`))) throw new Error("the row does not say it waits for you");
  if (await js(`!!document.querySelector(".chat .caret")`)) throw new Error("a caret shows while an action waits");
  await shot("parity-03-waiting");
  await click(".chat [data-decide][data-approve]");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the creation");
  await idle(C, "the creation turn to end");
  if (!exists("fresh.txt") || fs.readFileSync(path.join(work, "fresh.txt"), "utf8") !== "fresh\n") throw new Error("the file was not created");
  if (await js(`[...document.querySelectorAll(".chat .tch")].some((r) => /error/.test(r.textContent))`)) throw new Error("a red error row for a creation");

  await click("#mdl"); await click('[data-op="stop"]'); await click('[data-yes="stop"]');
  await until(`document.querySelector("#mdl .stx").textContent === "stopped"`, "the engine stopped", 60000);
};
