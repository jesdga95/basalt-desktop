// A fast engine's reply (hundreds of tokens a second, a long thought first) streams without layout shift: once the
// answer's block exists its top never moves, the fold's line (Thinking, then Thought for N s) stays one line, and the view follows the bottom
// only while the reader is there. Needs the same variables as plan-agent.cjs.
module.exports = async (h) => {
  const { js, click, until, wait, shot } = h;
  const { work } = require("./fake-setup.cjs").prepare();
  const { ask, idle } = require("./fake-setup.cjs").drivers({ js, click, until, wait }, work);
  const C = "#view .chatv";
  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "engine");
  await until(`document.querySelector(".page .eng-top [data-srv=start], #machine .hs.ready")`, "Start the engine", 30000);
  if (await js(`!document.querySelector("#machine .hs.ready")`)) await click(".page .eng-top [data-srv=start]");
  await until(`document.querySelector("#machine .hs.ready")`, "the fake model loaded", 60000);
  await require("./onb.cjs").nav(h, "chat");

  // every frame: where the answer's block sits in the thread, and how tall the thinking row is
  await js(`(() => { window.__lay = []; const t0 = performance.now(); const tick = () => {
    const thread = document.querySelector("${C} .thread"), msg = [...document.querySelectorAll("${C} .msg.a")].pop();
    const body = msg?.querySelector(".ai.body"), think = msg?.querySelector(".steps .ghead");
    if (thread && msg) window.__lay.push({ t: Math.round(performance.now() - t0), body: body ? Math.round(body.getBoundingClientRect().top - thread.getBoundingClientRect().top) : null, think: think ? Math.round(think.getBoundingClientRect().height) : null, text: body?.textContent.length ?? 0 });
    if (!window.__layStop) requestAnimationFrame(tick); }; requestAnimationFrame(tick); })()`);
  await ask(C, "[fast] go");
  await until(`(document.querySelector("${C} .msg.a .ai.body")?.textContent.length || 0) > 400`, "the answer streaming", 30000);
  await shot("stream-01-mid");
  await idle(C, "the reply to end");
  await wait(500);
  await js(`window.__layStop = true`);
  const lay = await js(`window.__lay`);
  const withBody = lay.filter((f) => f.body !== null);
  const tops = [...new Set(withBody.map((f) => f.body))], thinks = [...new Set(lay.filter((f) => f.think !== null).map((f) => f.think))];
  console.log(`recorded ${lay.length} frames, ${withBody.length} with the answer; answer tops ${JSON.stringify(tops)}; thinking row heights ${JSON.stringify(thinks)}`);
  await shot("stream-02-done");
  if (withBody.length < 10) throw new Error("too few frames with the answer to judge");
  if (tops.length > 1) throw new Error(`the answer moved while it streamed: tops ${JSON.stringify(tops)}`);
  if (thinks.length > 1) throw new Error(`the thinking row changed height: ${JSON.stringify(thinks)}`);

  // scrolled up, the reader stays where they are while the next reply streams
  const sc = `document.querySelector("${C} .scroll")`;
  await ask(C, "[fast] again");
  await until(`(([...document.querySelectorAll("${C} .msg.a")].pop()?.querySelector(".ai.body")?.textContent.length) || 0) > 50`, "the second answer streaming", 30000);
  await js(`${sc}.scrollTop = 0`);
  await wait(300);
  const held = await js(`${sc}.scrollTop`);
  await idle(C, "the second reply to end");
  if (held !== 0 || (await js(`${sc}.scrollTop`)) !== 0) throw new Error("the view moved while the reader was scrolled up");
};
