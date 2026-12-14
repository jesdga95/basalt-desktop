// The agent end to end without a GPU, on a stand-in engine (tools/fake-engine) that follows markers in the question:
// streaming and thinking, the title in the sidebar, regenerate, edit and resend, branch, stop and the queued question, a
// cut-off reply, Ctrl+K, parallel reads and a subagent as live steps, and the chat again after a reload. Edits, commands,
// the modes and git are plan-coding's; Salty on his own model is plan-salty's.
// Needs: E2E_MANAGER_DATA (the Manager's data folder), E2E_FAKE_ENGINE (the built fake engine), E2E_ENGINE_PORT, E2E_WORK_DIR.
module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const { work } = require("./fake-setup.cjs").prepare();
  const { ask, key, idle, lastAnswer } = require("./fake-setup.cjs").drivers({ js, click, until, wait }, work);
  const C = "#view .chatv";

  await require("./onb.cjs").pairBox(h);
  await until(`document.querySelector("#machine .hs")`, "the server row", 60000);
  if (await js(`!document.querySelector("#machine .hs.ready")`)) {
    await require("./onb.cjs").nav(h, "engine");
    await until(`document.querySelector(".page .eng-top .btn.primary, #machine .hs.ready")`, "Start the engine", 30000);
    if (await js(`!document.querySelector("#machine .hs.ready")`)) await click(".page .eng-top .btn.primary");
  }
  await until(`document.querySelector("#machine .hs.ready")`, "the fake model loaded", 60000);
  await require("./onb.cjs").nav(h, "chat");

  // a plain question streams, thinks (folded), is counted and gets a title in the sidebar
  await ask(C, "hello there");
  await until(`${lastAnswer(C)}.includes("Hello from the fake engine.")`, "the reply");
  await idle(C, "the reply to end");
  // a turn that only thought folds the thought into one line above the answer
  await until(`document.querySelector("${C} .msg.a .steps .ghead[data-thought]")?.textContent.startsWith("Thought")`, "the folded thought");
  if (await js(`document.querySelectorAll("${C} .msg.a .steps").length !== 1 || !document.querySelector("${C} .msg.a").firstElementChild.classList.contains("steps")`)) throw new Error("the thought is not one fold on top of the answer");
  await until(`document.querySelector("${C} .msg.a .meta")?.textContent.includes("tok/s")`, "the meta line");
  await until(`document.querySelector("#chats [data-chat]")?.textContent === "Fake engine greeting"`, "the title", 15000);
  if (await js(`document.querySelector("#ttl .tt")?.textContent !== "Fake engine greeting"`)) throw new Error("the title bar does not show the chat's title");
  await shot("agent-01-reply");

  // regenerate asks again; edit and resend replaces the question and its answer
  await click(`${C} [data-act="regen"]`);
  await until(`document.querySelectorAll("${C} .msg.a").length === 1 && ${lastAnswer(C)}.includes("Hello from the fake engine.")`, "the regenerated reply");
  await idle(C, "regenerate to end");
  await ask(C, "and a second question");
  await idle(C, "the second reply");
  if (await js(`document.querySelectorAll("${C} .msg.u").length !== 2`)) throw new Error("there are not two questions before the edit");
  await until(`document.querySelector('${C} [data-act="edit"]')`, "the Edit button after the reply");
  await click(`${C} [data-act="edit"]`);
  // the question is edited in place: Cancel and Escape put the bubble back, Send replaces the answer after it
  await until(`document.querySelector("${C} .msg.u .me.editing textarea")`, "the inline editor");
  if (await js(`!!document.querySelector(".dlg")`)) throw new Error("editing opened a modal");
  if (await js(`document.querySelector("${C} [data-edit-send]").disabled !== true`)) throw new Error("Send is enabled for an unchanged question");
  if (await js(`document.querySelectorAll("${C} .me.editing").length !== 1 || document.activeElement !== document.querySelector("${C} .me.editing textarea")`)) throw new Error("the editor is not focused");
  await click(`${C} [data-edit-cancel]`);
  await until(`!document.querySelector("${C} .me.editing") && document.querySelector("${C} .msg.u .me")?.textContent === "hello there"`, "Cancel restoring the bubble");
  await click(`${C} [data-act="edit"]`);
  await until(`document.querySelector("${C} .me.editing textarea")`, "the editor again");
  await js(`document.querySelector("${C} .me.editing textarea").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);
  await until(`!document.querySelector("${C} .me.editing")`, "Escape cancelling");
  await click(`${C} [data-act="edit"]`);
  await until(`document.querySelector("${C} .me.editing textarea")`, "the editor a third time");
  await js(`(() => { const t = document.querySelector("${C} .me.editing textarea"); t.value = "hello again"; t.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await until(`document.querySelector("${C} [data-edit-send]").disabled === false`, "Send enabled by a change");
  await shot("inlineedit-open");
  await js(`document.querySelector("${C} .me.editing textarea").dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }))`);
  await until(`document.querySelector("${C} .msg.u .me")?.textContent === "hello again"`, "the edited question");
  await idle(C, "the resent reply");
  await shot("inlineedit-sent");
  if (await js(`document.querySelectorAll("${C} .msg.u").length !== 1 || document.body.textContent.includes("and a second question")`)) throw new Error("the edit left the later turns");

  // branch from here makes a second chat
  const before = await js(`document.querySelectorAll("#chats [data-chat]").length`);
  await click(`${C} [data-act="branch"]`);
  await until(`document.querySelectorAll("#chats [data-chat]").length === ${before + 1}`, "the branched chat");

  // a chat's ⋯ is the only way to Rename and Delete; right-click opens nothing
  await js(`document.querySelector("#chats [data-chat]").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 60, clientY: 200 }))`);
  if (await js(`!!document.querySelector(".ctx")`)) throw new Error("right-click still opens a menu");
  await js(`document.querySelector("#chats .crow [data-cmenu]").click()`);
  await until(`document.querySelector(".ctx [data-ren]")`, "the chat's menu");
  if (await js(`document.querySelector("#chats [data-cmenu]").getAttribute("aria-expanded") !== "true"`)) throw new Error("the ⋯ does not show its menu is open");
  await shot("agent-chat-menu");
  await click(".ctx [data-ren]");
  await until(`document.querySelector(".dlg input[name=title]")`, "the rename dialog");
  await js(`(() => { const i = document.querySelector(".dlg input[name=title]"); i.value = "Renamed chat"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await shot("agent-chat-rename");
  await click(".dlg [data-dyes]");
  await until(`[...document.querySelectorAll("#chats [data-chat]")].some((c) => c.textContent === "Renamed chat")`, "the renamed chat");
  const count = await js(`document.querySelectorAll("#chats [data-chat]").length`);
  await js(`[...document.querySelectorAll("#chats .crow")].find((r) => r.textContent.includes("Renamed chat")).querySelector("[data-cmenu]").click()`);
  await click(".ctx [data-del]");
  await until(`document.querySelector(".dlg .btn.danger[data-dyes]")?.textContent === "Delete"`, "the red Delete");
  await click(".dlg [data-dyes]");
  await until(`document.querySelectorAll("#chats [data-chat]").length === ${count - 1}`, "the deleted chat");

  // thinking levels: a picker after the mode picker; Answer now ends a long thought
  await until(`document.querySelector("${C} [data-think]")`, "the thinking picker");
  if (!(await js(`document.querySelector("${C} [data-think]").textContent === "Thinking"`))) throw new Error("a chat with no pick does not read Thinking");
  await click(`${C} [data-think]`);
  // the engine's tiers for the model (the stand-in reports Qwen4's: xhigh, high, low, none), Off first, lowest up
  const lv = await js(`[...document.querySelectorAll("${C} [data-lv] b")].map((b) => b.textContent).join(",")`);
  if (lv !== "Off,Low,High,Extra high") throw new Error(`the levels are ${lv}`);
  await shot("agent-thinking-picker");
  await click(`${C} [data-lv="high"]`);
  if (!(await js(`document.querySelector("${C} [data-think]").textContent.includes("High")`))) throw new Error("the picker does not show High");
  await ask(C, "[think] a while");
  await until(`document.querySelector("${C} .fhead [data-anow]")`, "Answer now while it thinks", 20000);
  if (await js(`!document.querySelector("${C} .fhead .ghead .hl") || [...document.querySelectorAll("${C} .msg.a")].pop().querySelector(".ghead").textContent !== "Thinking"`)) throw new Error("the fold's line does not say Thinking with the loader");
  await shot("agent-thinking-answer-now");
  await click(`${C} .fhead [data-anow]`);
  await until(`${lastAnswer(C)}.includes("The answer, straight away.")`, "the answer after Answer now", 15000);
  await idle(C, "the answered reply");

  // stop keeps the text; a question typed during a reply goes back to the composer when the reply is stopped
  await ask(C, "[slow] count");
  await until(`${lastAnswer(C)}.includes("w3 ")`, "the slow reply to start");
  await js(`(() => { const t = document.querySelector("${C} textarea"); t.value = "next question"; })()`);
  await key(C, "Enter");
  await until(`document.querySelector("${C} .queued:not([hidden])")?.textContent.includes("Sends when this reply ends")`, "the queued note");
  const stoppedNow = `[...document.querySelectorAll("${C} .msg.a .meta")].some((e) => e.textContent.includes("stopped"))`;
  for (let n = 0; n < 10 && !(await js(stoppedNow)); n++) { await key(C, "Escape"); await wait(500); }
  await until(stoppedNow, "stopped");
  await until(`document.querySelector("${C} textarea").value === "next question"`, "the queued question back in the composer");
  if (!(await js(`${lastAnswer(C)}.includes("w3 ")`))) throw new Error("the stopped reply lost its text");
  await shot("agent-02-stopped");
  await js(`document.querySelector("${C} textarea").value = ""`);

  // a reply cut off by the engine says so, with Retry
  await ask(C, "[cut] please");
  await until(`[...document.querySelectorAll("${C} .msg.a .err")].some((e) => e.textContent.includes("The reply was cut off"))`, "the cut-off notice", 20000);
  await idle(C, "the cut reply to end");
  if (await js(`!document.querySelector('${C} [data-act="regen"][aria-label="Retry"]')`)) throw new Error("the cut-off reply offers no Retry");

  // Ctrl+K finds a chat by its words
  await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true }))`);
  await until(`document.querySelector(".ksw input")`, "the switcher");
  await js(`(() => { const i = document.querySelector(".ksw input"); i.value = "hello again"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await until(`document.querySelectorAll(".ksw .kr").length >= 2`, "the search hit");
  await js(`document.querySelector(".ksw input").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))`);

  // in a folder: reads run together and a subagent reports back, as live steps folded into "Worked for"
  await click('[data-p="files"]');
  await until(`document.querySelector("#p-files .trow")`, "the folder's files", 20000);
  await click('#tools [data-p="files"]');
  await ask(C, "[reads] look");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the reads");
  await idle(C, "the reads turn to end");
  await ask(C, "[task] find");
  await until(`${lastAnswer(C)}.includes("All done.")`, "the subagent's turn");
  await idle(C, "the subagent turn to end");
  const last = `[...document.querySelectorAll("${C} .msg.a")].pop()`;
  await until(`${last}.querySelector(".ghead")?.textContent.startsWith("Worked for")`, "the Worked row");
  if (await js(`!${last}.querySelector(".steps.open")`)) await js(`${last}.querySelector(".ghead").click()`);
  await until(`[...${last}.querySelectorAll(".srow")].some((r) => r.textContent.includes("Asked a subagent"))`, "the subagent's row");
  await shot("agent-03-helper");

  // one fold per turn: a thought, a read, a note with a listing, a thought and the answer; while it works the fold's
  // line says what it does now, and once it ends everything before the answer is in it, in order
  await ask(C, "[mix] look around");
  await until(`${last}.querySelector(".ghead .hl") && ${last}.querySelector(".ghead span")?.textContent === "Thinking" && ${last}.querySelector(".ghead em")?.textContent === "5 steps"`, "the live line thinking after 2 tools", 20000);
  if (await js(`${last}.querySelectorAll(".steps").length !== 1 || !${last}.querySelector(".fhead [data-anow]") || !!${last}.querySelector(".steps.open")`)) throw new Error("the live turn is not one folded line with Answer now");
  await until(`${lastAnswer(C)}.includes("nothing else in the folder needs it")`, "the mixed turn's answer", 20000);
  await idle(C, "the mixed turn to end");
  const folded = await js(`(() => { const m = ${last}; return { n: m.querySelectorAll(".steps").length, first: m.firstElementChild.classList.contains("steps"), line: m.querySelector(".ghead").textContent, open: !!m.querySelector(".steps.open"), out: m.querySelectorAll(":scope > .st, :scope > .ai.body").length }; })()`);
  if (folded.n !== 1 || !folded.first || folded.open || !/^Worked for \d+ s · 5 steps$/.test(folded.line) || folded.out !== 1) throw new Error(`the finished turn is not one fold above its answer: ${JSON.stringify(folded)}`);
  await js(`${last}.querySelector(".ghead").click()`);
  await until(`${last}.querySelector(".steps.open .glist")`, "the fold opened");
  const top = await js(`[...${last}.querySelector(".glist").children].map((e) => e.classList.contains("gsay") ? "note: " + e.textContent.trim() : e.textContent.trim())`);
  if (JSON.stringify(top) !== JSON.stringify(["1 tool, 2 thoughtsRead", "note: greet.txt says Hello. Now the rest of the folder.", "1 tool, 1 thoughtListed"])) throw new Error(`the opened fold does not read in order: ${JSON.stringify(top)}`);
  for (let n = 0; n < 2; n++) await js(`${last}.querySelector("[data-run][aria-expanded=false]")?.click()`);
  await until(`${last}.querySelectorAll(".grun").length === 2`, "both runs open");
  const order = await js(`[...${last}.querySelectorAll(".glist .grun .srow, .glist > .gsay")].map((e) => e.classList.contains("gsay") ? "note" : e.dataset.thought ? "thought" : e.textContent.split(" ")[0])`);
  if (order.join(",") !== "thought,Read,thought,note,Listed,thought") throw new Error(`the steps are not in the order they happened: ${order}`);
  await js(`${last}.querySelector(".grun [data-thought]").click()`);
  await until(`${last}.querySelector(".grun .tthink")?.textContent === "Let me think. "`, "a thought opened to its text");

  // after a reload the chat is there with its turns
  await js("location.reload()");
  await until(`document.querySelector("#chats [data-chat]")`, "the saved chats", 30000);
  await click("#chats [data-chat]");
  await until(`document.querySelectorAll("${C} .msg").length > 0`, "the saved chat's messages", 20000);
  await shot("agent-04-reopened");
};
