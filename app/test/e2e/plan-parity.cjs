// The rest of the chat's friction fixes (ux-log.md), end to end on the stand-in engine: the chat with the engine stopped
// (Start in place, a question typed while the model loads goes by itself), a coloured diff, a dropped file, leaving a
// chat while it streams, an edit that creates a file (a card waiting for you, no red error row).
// Needs the same variables as plan-agent.cjs.
const fs = require("node:fs");
const path = require("node:path");

module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const { work } = require("./fake-setup.cjs").prepare();
  const { ask, idle, lastAnswer, exists } = require("./fake-setup.cjs").drivers({ js, click, until, wait }, work);
  const C = "#view .chatv";

  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "chat");

  // 35: stopped engine, a Start button in the chat itself
  await until(`document.querySelector("${C} .hello [data-start]")`, "Start the engine in the chat", 30000);
  if (!(await js(`document.querySelector("${C} .hello h2").textContent === "The engine is not running"`))) throw new Error("no 'The engine is not running'");
  await shot("parity-01-stopped");
  // 32: a question typed before the model is loaded goes by itself once it is
  await click(`${C} .hello [data-start]`);
  await until(`document.querySelector("#machine .hs.starting, #machine .hs.ready")`, "the engine starting", 60000);
  await ask(C, "hello there");
  await until(`${lastAnswer(C)}.includes("Hello from the fake engine.")`, "the question that waited for the model", 90000);
  await idle(C, "the reply to end");

  // 11 and 14: a diff is coloured, Copy takes the plain text; the thought stays folded
  await ask(C, "[diff] show me");
  await until(`document.querySelector("${C} .msg.a pre[data-raw] .a") && document.querySelector("${C} .msg.a pre[data-raw] .d")`, "the coloured diff");
  await idle(C, "the diff reply to end");
  if (await js(`!!document.querySelector("${C} details.think[open]")`)) throw new Error("a thought opened by itself");
  await shot("parity-02-diff");

  // 5: a dropped file goes with the question as a chip, and stays on the question as a file card
  await js(`(() => { const dt = new DataTransfer(); dt.items.add(new File(["a note about basalt\\n"], "notes.txt", { type: "text/plain" })); document.querySelector("${C} .comp").dispatchEvent(new DragEvent("drop", { dataTransfer: dt, bubbles: true, cancelable: true })); })()`);
  await until(`document.querySelector("${C} .atts .att")?.textContent.includes("notes.txt")`, "the attachment chip");
  await ask(C, "what is in it");
  await until(`[...document.querySelectorAll("${C} .msg.u")].pop()?.querySelector(".fcard")?.textContent.includes("notes.txt")`, "the file on the question");
  await idle(C, "the file reply to end");

  // 10: opening another chat while a reply streams stops it and keeps what it wrote
  await ask(C, "[slow] count");
  await until(`${lastAnswer(C)}.includes("w3 ")`, "the slow reply to start");
  await click("#new");
  await until(`document.querySelectorAll("${C} .msg").length === 0`, "a fresh chat");
  await js(`document.querySelectorAll("#chats [data-chat]")[0].click()`);
  await until(`document.querySelectorAll("${C} .msg").length > 0`, "the chat again");
  await until(`[...document.querySelectorAll("${C} .msg.a .meta")].some((e) => e.textContent.includes("stopped")) && ${lastAnswer(C)}.includes("w3 ")`, "the stopped reply kept its text", 20000);

  // 33 and 17: an edit that creates a file waits for the user (no caret, no red row), then lands without an error
  await click('[data-p="files"]');
  await click("#p-files [data-openf]");
  await until(`document.querySelector("#p-files .trow")`, "the folder's files", 20000);
  await click("#p-files [data-x]");
  await ask(C, "[create] a file");
  await until(`document.querySelector("${C} .dock [data-allow=once]")`, "the creation to wait in the docked card");
  if (!(await js(`document.querySelector("${C} .dock .phead").textContent.includes("Wants to create a file")`))) throw new Error("the creation card does not say so");
  await until(`[...document.querySelectorAll("${C} .srow em.wait")].some((e) => e.textContent === "Waiting for you")`, "Waiting for you on the step");
  if (await js(`!!document.querySelector("${C} .caret")`)) throw new Error("a caret shows while an action waits");
  await shot("parity-03-waiting");
  await click(`${C} .dock [data-allow=once]`);
  await until(`${lastAnswer(C)}.includes("All done.")`, "the answer after the creation");
  await idle(C, "the creation turn to end");
  if (!exists("fresh.txt") || fs.readFileSync(path.join(work, "fresh.txt"), "utf8") !== "fresh\n") throw new Error("the file was not created");
  if (await js(`!![...document.querySelectorAll("${C} .msg.a")].pop().querySelector(".err")`)) throw new Error("a red error for a creation");
  await shot("parity-04-created");
};
