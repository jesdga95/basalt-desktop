// The whole onboarding on a Mac or any PC with no NVIDIA GPU, against a box on 127.0.0.1 (test/e2e/box.sh; E2E_BOX_PORT,
// E2E_BOX_CODE, and BASALT_E2E_FOUND listing the box as mDNS would): the connect list, the address and SSH screens, the pair
// screen with a code pasted through the real clipboard in every written form, the welcome, the model list, the setup rows,
// Ready with the speed measured on the stand-in engine's stream, and "Start chatting". Every screen is checked for scrolling.
const { fits } = require("./onb.cjs");

module.exports = async (h) => {
  const { js, click, until, shot, paste, press } = h;
  const port = process.env.E2E_BOX_PORT, code = process.env.E2E_BOX_CODE;
  if (!port || !code) throw new Error("set E2E_BOX_PORT and E2E_BOX_CODE");
  const boxes = () => js(`[...document.querySelectorAll("[data-code]")].map((i) => i.value).join(" ")`);

  await until(`document.querySelector(".machines.onb [data-found]")`, "the box in the connect list", 30000);
  if (!await js(`document.body.classList.contains("onboarding")`)) throw new Error("body.onboarding is not set");
  if (await js(`!!document.querySelector(".obin [data-local]")`)) throw new Error("the connect screen still offers this PC");
  const row = await js(`document.querySelector("[data-found]").textContent`);
  if (!/server/.test(row) || !/RTX 5090 and RTX 5060 Ti · 127\.0\.0\.1/.test(row)) throw new Error(`the box row is wrong: ${row}`);
  await fits(h, "r01-connect");
  await shot("r01-connect");

  await click("[data-addr]");
  await until(`document.querySelector("[data-addrgo]")`, "the address screen");
  await fits(h, "r02-address");
  await shot("r02-address");
  await click("[data-obback]");
  await click("[data-obssh]");
  await until(`document.querySelector("[data-sshhost]")`, "the SSH screen");
  await fits(h, "r03-ssh");
  await shot("r03-ssh");
  await click("[data-obback]");

  await click("[data-found]");
  await until(`document.querySelector("[data-code]")`, "the pair screen");
  const lede = await js(`document.querySelector(".lede").textContent`);
  if (!lede.includes("basalt-manager pair")) throw new Error(`the lede does not name the command: ${lede}`);
  await fits(h, "r04-pair");

  // every written form of the code, pasted through the clipboard into the focused box, fills all three and focuses Connect
  const flat = code.replace(/\s/g, "");
  const forms = [code, `${flat.slice(0, 3)}-${flat.slice(3, 6)}-${flat.slice(6)}`, flat.toLowerCase(), `  ${code}\n`];
  for (const form of forms) {
    await js(`document.querySelectorAll("[data-code]").forEach((i) => { i.value = ""; i.dispatchEvent(new Event("input", { bubbles: true })); }); document.querySelector('[data-code="0"]').focus()`);
    await paste(form);
    const got = await boxes();
    if (got !== code) throw new Error(`pasting ${JSON.stringify(form)} gave "${got}", not "${code}"`);
    if (!await js(`document.activeElement === document.querySelector("[data-pair]")`)) throw new Error(`Connect is not focused after pasting ${JSON.stringify(form)}`);
  }
  // a paste into the last box fills all three as well
  await js(`document.querySelector('[data-code="2"]').focus()`);
  await paste(flat);
  if (await boxes() !== code) throw new Error("pasting into the last box did not fill all three");
  await shot("r05-code");

  // a wrong code says so and stays on the screen
  await js(`document.querySelector('[data-code="0"]').focus()`);
  await paste("222 222 222");
  await press("Return");
  await until(`document.querySelector(".err")`, "the wrong code refused", 30000);
  await shot("r06-wrong-code");
  await js(`document.querySelector('[data-code="0"]').focus()`);
  await paste(code);
  await press("Return");

  await until(`document.querySelector(".first [data-setup]:not([disabled])")`, "the box's welcome", 60000);
  if (await js(`!!document.querySelector(".foot") && getComputedStyle(document.querySelector(".foot")).display !== "none"`)) throw new Error("the status footer shows during onboarding");
  const title = await js(`document.querySelector(".first h1").textContent`);
  if (!/^Your RTX 5090 can run Qwen4/.test(title)) throw new Error(`welcome headline: ${title}`);
  const lede2 = await js(`document.querySelector(".first .lede").textContent`);
  if (!/already on server/.test(lede2)) throw new Error(`the welcome does not say the model is already there: ${lede2}`);
  if (await js(`!!document.querySelector("[data-have], [data-remote]")`)) throw new Error("the welcome still offers the file picker or another machine");
  await fits(h, "r07-welcome");
  await shot("r07-welcome");

  await click("[data-models]");
  await until(`document.querySelectorAll(".first .row").length >= 2`, "the model list");
  await fits(h, "r08-models");
  await shot("r08-models");
  await click("[data-back]");
  await until(`document.querySelector(".first [data-setup]")`, "back on the welcome");

  await press("Return");
  await until(`document.querySelector(".first .part")`, "the setup rows", 30000);
  await fits(h, "r09-setup");
  await shot("r09-setup");
  await until(`document.querySelector("[data-continue]")`, "Continue once every part is done", 90000);
  if (await js(`document.activeElement !== document.querySelector("[data-continue]")`)) throw new Error("Continue does not take focus");
  // Continue: a normal-size button, left-aligned with the rows, 36 px below the last bar
  const cont = await js(`(() => { const b = document.querySelector("[data-continue]").getBoundingClientRect(), p = document.querySelector(".parts").getBoundingClientRect(); return { gap: Math.round(b.top - p.bottom), left: Math.round(b.left - p.left), wide: b.width < p.width / 2 }; })()`);
  if (cont.gap !== 36 || cont.left !== 0 || !cont.wide) throw new Error(`Continue on the setup screen: ${JSON.stringify(cont)}`);
  if (!(await js(`document.querySelector(".lede").textContent`)).startsWith("You can close this window. Setup keeps going on")) throw new Error("the setup lede");
  await fits(h, "r09b-setup-done");
  await shot("r09b-setup-done");
  await press("Return");
  await until(`document.querySelector(".first h1.big")`, "the Ready screen", 30000);
  await until(`Number(document.querySelector("#rate").dataset.rate) > 0 && !document.querySelector("[data-again]").disabled`, "a measured speed after the stream ends", 60000);
  const text = await js(`document.querySelector("#out").textContent`);
  if (!/Hello from the fake engine/.test(text)) throw new Error(`the demo answer is not the stand-in's: ${text}`);
  const label = await js(`document.querySelector(".first .label").textContent`);
  if (!/is ready on server$/.test(label)) throw new Error(`ready label: ${label}`);
  await fits(h, "r10-ready");
  await shot("r10-ready");
  await click("[data-again]");
  await until(`document.querySelector("[data-again]").disabled`, "the demo running again");
  await until(`!document.querySelector("[data-again]").disabled`, "the demo done again", 60000);
  await press("Return");
  await until(`document.querySelector("#view .chatv .box textarea")`, "the chat", 20000);
  if (await js(`document.body.classList.contains("onboarding")`)) throw new Error("body.onboarding is still set in the chat");
  await shot("r11-chat");
};
