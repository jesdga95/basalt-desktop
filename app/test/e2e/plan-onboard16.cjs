// A 16 GB card (stand-in nvidia-smi in fake-gpu-16gb/), this PC's own Manager: the welcome names the card and says the
// experts that do not fit stay in RAM, the model list shows what runs here fastest first, and a pack that is already on
// disk is found by itself in the usual places (E2E_HOME/Downloads holds a sparse Qwen4 pack of the right size, and the
// Manager runs with HOME set to it), so the welcome says it is already there. Nothing is downloaded or started.
const { fits } = require("./onb.cjs");

module.exports = async (h) => {
  const { js, click, until, shot } = h;
  await until(`document.querySelector(".first [data-setup]")`, "the welcome", 60000);
  const title = await js(`document.querySelector(".first h1").textContent`);
  if (!/^Your RTX 5060 Ti can run Qwen4/.test(title)) throw new Error(`welcome headline: ${title}`);
  const card = await js(`document.querySelector(".first .pick p").textContent`);
  if (!/experts that don't fit the GPU stay in RAM/.test(card)) throw new Error(`the card does not say where the experts go: ${card}`);
  await until(`document.querySelector(".first .lede").textContent.includes("already on this PC")`, "the pack found on disk", 20000);
  if (await js(`!!document.querySelector("[data-have], [data-remote]")`)) throw new Error("the welcome offers the file picker or another machine");
  await fits(h, "onboard3-01-welcome-16gb");
  await shot("onboard3-01-welcome-16gb");
  await click(".first [data-models]");
  await until(`document.querySelectorAll(".first .row").length >= 3`, "the model list", 10000);
  const rows = await js(`[...document.querySelectorAll(".first .row")].map((r) => r.textContent)`);
  if (!rows.some((r) => /Gemma/.test(r))) throw new Error(`no Gemma that fits: ${rows.join(" | ")}`);
  if (rows.some((r) => /does not fit/.test(r))) throw new Error("a model that does not fit is listed");
  await fits(h, "onboard3-02-models");
  await shot("onboard3-02-models");
};
