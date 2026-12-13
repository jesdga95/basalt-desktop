// A 16 GB card (stand-in nvidia-smi in fake-gpu-16gb/): the welcome says what it chose and why, "Other models" lists
// every model with how it fits, and "I already have the model file" takes a folder (E2E_PICK_FOLDER, which holds an
// empty Qwen4-35B-A3B-NVFP4.basalt) and then shows the pack as on disk (what is left to download is the engine and CUDA libraries). Nothing is downloaded or started.
module.exports = async ({ js, click, until, shot }) => {
  await until(`document.querySelector(".first [data-setup]")`, "the welcome", 60000);
  await until(`document.querySelector(".first .why")`, "the note on what was chosen", 20000);
  const why = await js(`document.querySelector(".first .why").textContent`);
  if (!/16 GB/.test(why) || !/RAM/.test(why)) throw new Error(`the note does not say why: ${why}`);
  await shot("onboard2-01-welcome-16gb");
  await click(".first [data-models]");
  await until(`document.querySelectorAll(".first .orow").length >= 4`, "the other models", 10000);
  const rows = await js(`[...document.querySelectorAll(".first .orow")].map((r) => r.textContent)`);
  if (!rows.some((r) => /Gemma/.test(r) && /fits on the RTX 5060 Ti/.test(r))) throw new Error(`no Gemma that fits: ${rows.join(" | ")}`);
  if (!await js(`!!document.querySelector(".first .orow.no")`)) throw new Error("no row that does not fit");
  await shot("onboard2-02-other-models");
  await click(".first [data-back]");
  await until(`document.querySelector(".first [data-have]")`, "the have-the-file link");
  await click(".first [data-have]");
  await until(`document.querySelector(".first .obcard")?.textContent.includes("is on disk")`, "the pack on disk after picking the folder", 20000);
  await shot("onboard2-03-have-the-file");
};
