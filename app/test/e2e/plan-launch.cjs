// The app opens with its bundled agent and walks to the Machines page: for platforms that cannot run an engine
// (macOS), where the agent still starts but there is no GPU box on this computer. Main exits the run if the agent
// fails to start, so reaching the page means the agent announced its port.
module.exports = async ({ js, until, shot }) => {
  await until(`document.querySelector('[data-go="machines"]')`, "the app", 60000);
  await js(`document.querySelector('[data-go="machines"]').click()`);
  await until(`document.querySelector(".left .lbl")`, "the Machines page");
  // the bundled agent answers: a new chat is made and listed
  const ok = await js(`(async () => { const c = await window.basalt.agent.request("POST", "/a/v1/chats", { title: "launch", turns: [{ role: "user", content: "hello" }] }); const l = await window.basalt.agent.request("GET", "/a/v1/chats"); return !!c.id && l.chats.some((x) => x.id === c.id); })()`);
  if (!ok) throw new Error("the bundled agent did not list the chat it made");
  await shot("launch-machines");
};
