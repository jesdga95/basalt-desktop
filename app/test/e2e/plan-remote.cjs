// The remote path as onboarding, on a PC with no NVIDIA GPU: a box's Manager (E2E_BOX_PORT, E2E_BOX_CODE, on
// 127.0.0.1) is paired by address and code, then the welcome is for that box. Counts: 2 clicks to the box's welcome.
module.exports = async ({ js, click, until, shot }) => {
  const port = process.env.E2E_BOX_PORT, code = process.env.E2E_BOX_CODE;
  if (!port || !code) throw new Error("set E2E_BOX_PORT and E2E_BOX_CODE");
  await until(`document.querySelector(".machines.ob [data-pairlan]")`, "the remote onboarding");
  await until(`!document.querySelector(".machines.ob [data-search]")?.textContent || document.querySelector(".obrow")`, "the list");
  await shot("onboard2-04-remote");
  await click("[data-pairlan]");
  await until(`document.querySelector("[data-host]")`, "the address and code step");
  await js(`(() => { const set = (sel, v) => { const i = document.querySelector(sel); i.value = v; i.dispatchEvent(new Event("input", { bubbles: true })); };
    set("[data-host]", "127.0.0.1"); set("[data-port]", ${JSON.stringify(port)}); set('[data-code="0"]', ${JSON.stringify(code)}); })()`);
  const filled = await js(`[...document.querySelectorAll("[data-code]")].map((i) => i.value).join("")`);
  if (filled !== code.toUpperCase()) throw new Error(`a pasted code did not fill the boxes: ${filled}`);
  await shot("onboard2-05-code");
  await click("[data-pair]");
  await until(`document.querySelector(".first .eyebrow") && !document.querySelector(".machines")`, "the box's welcome", 60000);
  const eyebrow = await js(`document.querySelector(".first .eyebrow").textContent`);
  if (/^This PC/.test(eyebrow)) throw new Error(`the welcome is for this PC, not the box: ${eyebrow}`);
  await shot("onboard2-06-box-welcome");
};
