// Shared by the onboarding plans: no onboarding screen scrolls, at the smallest window and at the plan's size.
module.exports.fits = async ({ js, resize, shot }, name) => {
  for (const [w, h] of [[960, 640], [1440, 900]]) {
    await resize(w, h);
    const m = await js(`(() => { const s = document.scrollingElement, o = document.querySelector(".onb"), sc = document.querySelector(".onb .screen");
      const r = sc && sc.getBoundingClientRect(), b = o && o.getBoundingClientRect();
      return { doc: s.scrollHeight - s.clientHeight, onb: o ? o.scrollHeight - o.clientHeight : null, onbW: o ? o.scrollWidth - o.clientWidth : null,
        inside: r && b ? r.top >= b.top - 1 && r.bottom <= b.bottom + 1 && r.right <= b.right + 1 : null, h: window.innerHeight }; })()`);
    if (m.doc > 0 || m.onb > 0 || m.onbW > 0 || m.inside === false) throw new Error(`${name} does not fit at ${w}x${h}: ${JSON.stringify(m)}`);
    if (w === 960) await shot(`${name}-min`);
  }
};

/**
 * Pairs the box the plan was started with (test/e2e/box.sh: E2E_BOX_PORT, E2E_BOX_CODE) the way a person does: Connect by
 * address, then the code pasted into the pair screen. Does nothing when a machine is already paired.
 */
module.exports.pairBox = async ({ js, click, until, paste, press }) => {
  const port = process.env.E2E_BOX_PORT, code = process.env.E2E_BOX_CODE;
  if (!port || !code) throw new Error("set E2E_BOX_PORT and E2E_BOX_CODE (test/e2e/box.sh)");
  const shell = `!document.body.classList.contains("onboarding") && !!document.querySelector("#view").firstElementChild && document.querySelector("#machine span")?.textContent !== "No server"`;
  await until(`document.querySelector(".machines.onb [data-addr]") || (${shell})`, "the app", 60000);
  if (await js(shell)) return;
  await click("[data-addr]");
  await until(`document.querySelector("[data-host]")`, "the address field");
  await js(`(() => { const i = document.querySelector("[data-host]"); i.value = "127.0.0.1:${port}"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click("[data-addrgo]");
  await until(`document.querySelector("[data-code]")`, "the pair screen");
  await js(`document.querySelector('[data-code="0"]').focus()`);
  await paste(code);
  await press("Return");
  await until(shell, "the app after pairing", 60000);
};
