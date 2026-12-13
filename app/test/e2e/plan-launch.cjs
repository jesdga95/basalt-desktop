// The app opens with its bundled agent and shows the chat page: for platforms that cannot run an engine (macOS),
// where the agent still runs but there is no GPU box on this computer.
module.exports = async ({ js, click, until, shot }) => {
  await until(`document.querySelector('[data-go="chat"]')`, "the app", 60000);
  await js(`document.querySelector('[data-go="chat"]').click()`);
  await until(`document.querySelector(".chat .list")`, "the chat page, which needs the agent's chat list", 30000);
  await shot("launch-01-chat");
  await js(`document.querySelector('[data-go="machines"]').click()`);
  await until(`document.querySelector(".left .lbl")`, "the Machines page");
  await shot("launch-02-machines");
};
