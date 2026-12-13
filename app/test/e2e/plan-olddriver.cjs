// The first run with a card whose driver is too old, through a stand-in nvidia-smi on PATH (test/e2e/fake-gpu/):
// the app sees a GPU and sets up this PC by itself, and the first run page names the driver found and the one needed,
// with the download link, in place of the setup button.
module.exports = async ({ until, shot }) => {
  await until(`document.querySelector(".first .obfix h2")`, "the first run page, without a click", 60000);
  await until(`document.querySelector(".first .obfix h2").textContent.includes("driver is older")`, "the old driver named", 20000);
  await until(`document.querySelector(".first .obfix .kv").textContent.includes("550.54.14")`, "the version found", 5000);
  await until(`!!document.querySelector(".first .obfix [data-open-url]") && !document.querySelector(".first [data-setup]")`, "the driver link instead of setup", 5000);
  await shot("07-first-run-old-driver");
};
