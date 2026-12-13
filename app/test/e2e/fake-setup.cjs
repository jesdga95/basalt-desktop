// What the end-to-end plans on the stand-in engine (tools/fake-engine) share: the Manager's data folder made to hold a
// fake engine and model, the working folder, and the little drivers for the chat.
// Needs: E2E_MANAGER_DATA (the Manager's data folder), E2E_FAKE_ENGINE (the built fake engine), E2E_ENGINE_PORT, E2E_WORK_DIR.
const fs = require("node:fs");
const path = require("node:path");

exports.prepare = () => {
  const data = process.env.E2E_MANAGER_DATA, engine = process.env.E2E_FAKE_ENGINE, work = process.env.E2E_WORK_DIR;
  if (!data || !engine || !work) throw new Error("set E2E_MANAGER_DATA, E2E_FAKE_ENGINE and E2E_WORK_DIR");
  const exe = process.platform === "win32" ? "basalt.exe" : "basalt";
  fs.mkdirSync(path.join(data, "engines", "v9.0.1", "bin"), { recursive: true });
  fs.copyFileSync(engine, path.join(data, "engines", "v9.0.1", "bin", exe));
  fs.chmodSync(path.join(data, "engines", "v9.0.1", "bin", exe), 0o755);
  fs.writeFileSync(path.join(data, "engines", "active"), "v9.0.1");
  // the CUDA libraries are already "fetched"
  fs.mkdirSync(path.join(data, "cuda", "13.1.0.3"), { recursive: true });
  fs.writeFileSync(path.join(data, "cuda", "13.1.0.3", ".complete"), "");
  fs.mkdirSync(path.join(data, "models"), { recursive: true });
  const pack = path.join(data, "models", "fake.basalt");
  fs.writeFileSync(pack, "");
  fs.writeFileSync(path.join(data, "basalt_config.json"), JSON.stringify({ models: [{ alias: "fake", model: pack }] }));
  fs.writeFileSync(path.join(data, "manager.json"), JSON.stringify({ engine_port: Number(process.env.E2E_ENGINE_PORT || 18172) }));
  fs.rmSync(work, { recursive: true, force: true });
  fs.mkdirSync(work, { recursive: true });
  fs.writeFileSync(path.join(work, "greet.txt"), "Hello world\n");

  return { data, work };
};

exports.drivers = ({ js, click, until, wait }, work) => {
  /** The chat's folder through "Choose another folder" (the system dialog answers E2E_PICK_FOLDER). */
  const folder = async (box) => {
    await until(`document.querySelector("${box} [data-pickf-other]")`, "the folder picker", 30000);
    await click(`${box} [data-pickf-other]`);
    await until(`document.querySelector("#ttl .in")`, "the folder in the title bar", 20000);
  };
  // a chat still waiting for its folder gets the stand-in one first
  const send = (box, text) => js(`(() => { const t = document.querySelector("${box} textarea"); t.value = ${JSON.stringify(text)}; t.dispatchEvent(new Event("input", { bubbles: true })); t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); })()`);
  const ask = async (box, text) => {
    if (await js(`!!document.querySelector("${box} textarea")?.disabled && !!document.querySelector("${box} [data-pickf-other]")`)) await folder(box);
    return send(box, text);
  };
  const key = (box, k) => js(`document.querySelector("${box} textarea").dispatchEvent(new KeyboardEvent("keydown", { key: ${JSON.stringify(k)}, bubbles: true }))`);
  const idle = (box, what) => until(`!document.querySelector("${box} .caret") && !document.querySelector("${box} .send.stop") && !document.querySelector("${box} .spin")`, what, 30000);
  const lastAnswer = (box) => `([...document.querySelectorAll("${box} .msg.a")].pop()?.textContent || "")`;
  const exists = (f) => fs.existsSync(path.join(work, f));
  return { ask, key, idle, lastAnswer, exists, folder };
};
