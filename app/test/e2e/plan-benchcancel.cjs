// Cancel really stops the engine: the benchmark's Cancel and the chat's Stop each close their request all the way to the
// stand-in engine (tools/fake-engine, which logs every chat request at /v1/fake/log and marks one whose client went away
// "cancelled"). The engine must see the request end within a second of the click, and the benchmark must start no later step.
// Needs the same variables as plan-agent.cjs.
module.exports = async (h) => {
  const { js, click, until, wait } = h;
  const { work } = require("./fake-setup.cjs").prepare();
  const { ask, key, lastAnswer } = require("./fake-setup.cjs").drivers({ js, click, until, wait }, work);
  const C = "#view .chatv";
  const log = () => js(`window.basalt.manager.request("GET", "/v1/fake/log")`);
  const nav = (p) => require("./onb.cjs").nav(h, p);

  await require("./onb.cjs").pairBox(h);
  await nav("engine");
  await until(`document.querySelector(".page .eng-top [data-srv=start], #machine .hs.ready")`, "Start the engine", 30000);
  if (await js(`!document.querySelector("#machine .hs.ready")`)) await click(".page .eng-top [data-srv=start]");
  await until(`document.querySelector("#machine .hs.ready")`, "the fake model loaded", 60000);

  // the benchmark: Cancel during its first step
  await nav("models");
  await until(`document.querySelector("[data-bench]")`, "the loaded model's benchmark button", 30000);
  await click("[data-bench]");
  await until(`document.querySelector(".dlg [data-dyes]")?.textContent === "Run it"`, "the benchmark question");
  const before = (await log()).length;
  await click(".dlg [data-dyes]");
  await until(`document.querySelector(".bench .br")`, "the benchmark running");
  for (let i = 0; i < 40 && (await log()).length === before; i++) await wait(50);
  let l = await log();
  if (l.length !== before + 1 || l[before].end !== null) throw new Error(`the first step did not start running: ${JSON.stringify(l.slice(before))}`);
  const t0 = Date.now();
  await click(".bench [data-bstop]");
  let ended = false;
  while (Date.now() - t0 < 1000 && !ended) { await wait(50); ended = (await log())[before].end !== null; }
  l = await log();
  if (!ended) throw new Error(`the engine still ran the benchmark's request 1 s after Cancel: ${JSON.stringify(l[before])}`);
  if (l[before].end !== "cancelled") throw new Error(`the request ended as ${l[before].end}, not cancelled`);
  console.log(`benchmark cancel: the engine saw the request end ${Date.now() - t0} ms after the click (at most)`);
  // a step is 2.4 s: waiting past it shows that no later step starts
  await wait(3500);
  l = await log();
  if (l.length !== before + 1) throw new Error(`a later benchmark step started after Cancel: ${JSON.stringify(l.slice(before + 1))}`);
  if (await js(`!!document.querySelector(".bench")`)) throw new Error("the benchmark dialog is still up after Cancel");

  // the chat's Stop, the same way
  await nav("chat");
  const n0 = (await log()).length;
  await ask(C, "[slow] count");
  await until(`${lastAnswer(C)}.includes("w3 ")`, "the slow reply to start");
  const t1 = Date.now();
  const stoppedNow = `[...document.querySelectorAll("${C} .msg.a .meta")].some((e) => e.textContent.includes("stopped"))`;
  for (let n = 0; n < 10 && !(await js(stoppedNow)); n++) { await key(C, "Escape"); await wait(500); }
  await until(stoppedNow, "stopped");
  let cancelled = false;
  while (Date.now() - t1 < 4000 && !cancelled) { await wait(50); cancelled = (await log()).slice(n0).some((r) => r.end === "cancelled"); }
  if (!cancelled) throw new Error(`the engine did not see the chat's request end after Stop: ${JSON.stringify((await log()).slice(n0))}`);
  console.log("chat stop: the engine saw its request end as cancelled");
};
