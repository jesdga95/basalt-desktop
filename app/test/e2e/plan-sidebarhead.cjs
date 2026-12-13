// The sidebar's header row: the same 52px on every OS and state, so New chat never moves; the toggle puts the sidebar
// away and the top bar's own copy brings it back. macOS states are forced with the body classes (the traffic lights
// are drawn by the system and do not show in these shots).
// Needs the same box as plan-nogpu.cjs (test/e2e/box.sh bare).
module.exports = async (h) => {
  const { js, until, click, wait, shot } = h;
  await require("./onb.cjs").pairBox(h);
  const set = (mac, fs) => js(`document.body.classList.toggle("mac", ${mac}); document.body.classList.toggle("fs", ${fs})`);
  const y = () => js(`document.querySelector("#new").getBoundingClientRect().top`);
  const shown = () => js(`getComputedStyle(document.querySelector(".side")).display !== "none"`);
  await set(false, false); await wait(200);
  const y0 = await y();
  if (await js(`document.querySelector(".shead").getBoundingClientRect().height`) !== 52) throw new Error("the header is not 52px");
  await shot("header-linux", ".side", 0);
  for (const [name, m, f] of [["mac", true, false], ["mac-fs", true, true]]) {
    await set(m, f); await wait(200);
    if (await y() !== y0) throw new Error(`New chat moved in ${name}`);
    await shot(`header-${name}`, ".side", 0);
  }
  await set(false, false);
  await click(".shead [data-side]"); await wait(300);
  if (await shown()) throw new Error("the sidebar stayed");
  await until(`getComputedStyle(document.querySelector(".top .topside")).display !== "none"`, "the toggle in the top bar");
  await shot("collapsed");
  await set(true, false); await wait(200); await shot("collapsed-mac");
  await set(true, true); await wait(200); await shot("collapsed-mac-fs");
  await set(false, false);
  await click(`[data-p="salty"]`); await wait(500);
  await shot("collapsed-panel");
  await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "b", ctrlKey: true }))`); await wait(300);
  if (!await shown()) throw new Error("Ctrl+B did not bring the sidebar back");
  await shot("with-panel");
  await js(`document.dispatchEvent(new KeyboardEvent("keydown", { key: "b", ctrlKey: true }))`); await wait(200);
  await js(`location.reload()`); await until(`document.querySelector("#new")`, "the reload");
  if (!await js(`document.querySelector(".win").classList.contains("side-off")`)) throw new Error("the choice was not kept");
};
