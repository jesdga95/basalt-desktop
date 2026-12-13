// The renderer: the top bar, the pages, the Salty drawer and the footer, all drawn from the store.
import { Convo } from "./convo";
import { $, clock, errText, esc, html, ICON, MARK, num, short } from "./dom";
import { api, emit, handle, loadedModel, onChange, req, resetMachine, S, type ServerStatus } from "./store";
import { chatView } from "./views/chat";
import { engineView } from "./views/engine";
import { firstView } from "./views/first";
import { machinesView } from "./views/machines";
import { modelsView } from "./views/models";
import { settingsView } from "./views/settings";
import { bindShell, type Page, type View } from "./views/view";
import { openSwitcher } from "./views/switcher";

const PAGES: Record<Page, () => View> = { first: firstView, chat: chatView, models: modelsView, engine: engineView, machines: machinesView, settings: settingsView };
const NAV: [Page, string][] = [["chat", "Chat"], ["models", "Models"], ["engine", "Engine"], ["machines", "Machines"]];

const app = $("#app");
const mac = api.window.platform === "darwin";
app.innerHTML = `<header class="top"><div class="brand">${MARK}<span class="wordmark">Basalt</span></div>`
  + `<button type="button" class="mdl" id="mdl"></button><nav class="nav" id="nav"></nav>`
  + (mac ? "" : `<div class="wc"><button type="button" data-win="minimize" title="Minimize"><svg viewBox="0 0 11 11"><path d="M1 5.5h9"/></svg></button><button type="button" data-win="maximize" title="Maximize"><svg viewBox="0 0 11 11"><rect x="1.5" y="1.5" width="8" height="8"/></svg></button><button type="button" data-win="close" title="Close"><svg viewBox="0 0 11 11"><path d="M1.5 1.5l8 8M9.5 1.5l-8 8"/></svg></button></div>`)
  + `</header><div class="main"><div class="view" id="view"></div><aside class="drawer" id="drawer" hidden></aside></div><footer class="foot" id="foot"></footer><div id="pop"></div><div id="toast"></div>`;
// macOS keeps its traffic lights at the bar's left
if (mac) { $(".top").style.paddingLeft = "84px"; $(".top").style.paddingRight = "24px"; }

let page: Page = "machines";
let view: View | null = null;
let popover: "mdl" | "dots" | null = null;
let confirmOp = "";

function go(p: Page, arg?: unknown): void {
  if (!S.machine && p !== "machines") p = "machines";
  view?.unmount?.();
  page = p;
  const el = $("#view");
  el.innerHTML = "";
  view = PAGES[p]();
  el.appendChild(view.el);
  view.mount?.(arg);
  closePop();
  drawTop();
  drawFoot();
}

function toast(message: string): void {
  const t = $("#toast");
  t.innerHTML = `<div class="toast"><b>That did not work.</b> ${esc(message)}</div>`;
  setTimeout(() => { if (t.textContent?.includes(message)) t.innerHTML = ""; }, 9000);
}

/** The model control's state word: what the engine is doing now. */
function stateWord(): [string, string] {
  const s = S.server.state;
  if (s === "failed") return ["failed", "bad"];
  if (s === "stopped") return ["stopped", ""];
  if (s === "starting" || !S.frame) return ["starting", "busy"];
  const live = S.frame.live || {};
  const model = loadedModel();
  if (live.state === "loading" || live.load) return ["loading", "busy"];
  if (!model) return ["no model", ""];
  if (S.frame.models?.find?.((m: { id: string; asleep?: boolean }) => m.id === model)?.asleep) return ["asleep", ""];
  if (live.state === "reading") return ["reading", "ready"];
  if (live.state === "generating" || (live.slots?.active ?? 0) > 0) return ["answering", "ready"];
  return ["ready", "ready"];
}

function drawTop(): void {
  const m = S.machine;
  const mdl = $("#mdl");
  if (!m) {
    mdl.className = "mdl";
    mdl.innerHTML = `No machine<i class="chev"></i>`;
  } else {
    const [word, cls] = stateWord();
    const model = loadedModel() || (S.frame?.engine?.model as string) || "";
    mdl.className = `mdl ${page === "first" ? "" : cls}`;
    mdl.innerHTML = `${esc(m.name)}${model ? ` · ${esc(model)}` : ""}<span class="stx">${esc(page === "first" ? "setting up" : word)}</span><i class="chev"></i>`;
  }
  const drawer = !$("#drawer").hidden;
  html($("#nav"), (page === "first" ? "" : NAV.map(([p, label]) => `<a data-go="${p}" class="${page === p ? "on" : ""}">${label}</a>`).join("") + `<span class="vsep"></span>`)
    + `<button type="button" class="btn" data-salty${drawer ? ' style="border-color:var(--accent)"' : ""}>Salty</button>`
    + `<button type="button" class="dots${popover === "dots" || page === "settings" ? " on" : ""}" data-dots>···</button>`);
}

function drawFoot(): void {
  const f = $("#foot");
  if (!S.machine) { html(f, `<span>No machine yet</span><span class="r">Basalt Desktop 0.1.0</span>`); return; }
  const custom = view?.foot?.();
  if (custom != null) { html(f, custom); return; }
  const last = S.logs.length ? S.logs[S.logs.length - 1] : null;
  const t = S.frame?.totals;
  const totals = t && num(t.requests) ? `${short(t.requests)} requests · ${short(t.prompt || 0)} prompt · ${short(t.written || 0)} output` : "Basalt Desktop 0.1.0";
  html(f, `<span>${clock()}</span><span>${esc(S.machine.name)}</span><span>${esc(last ? last.text.slice(0, 110) : `engine ${S.server.state}`)}</span><span class="r">${esc(totals)}</span>`);
}

/* ---- popovers: the model control (machines and engine actions) and the menu ---- */
function closePop(): void { popover = null; confirmOp = ""; $("#pop").innerHTML = ""; }

function drawPop(): void {
  const pop = $("#pop");
  if (!popover) { pop.innerHTML = ""; return; }
  if (popover === "dots") {
    const r = $("[data-dots]").getBoundingClientRect();
    pop.innerHTML = `<div class="pp" style="top:${r.bottom + 8}px;right:${innerWidth - r.right}px;min-width:240px">`
      + `<button class="mi" data-go="settings">Settings</button><button class="mi" data-go="settings" data-open="storage">Storage and caches</button><button class="mi" data-go="engine">Engine and versions</button><button class="mi" data-go="machines">Machines</button>`
      + `<div class="hr"></div><div class="lab">Basalt Desktop 0.1.0</div></div>`;
    return;
  }
  const r = $("#mdl").getBoundingClientRect();
  const s = S.server.state, model = loadedModel();
  const asleep = !!S.frame?.models?.find?.((m: { id: string; asleep?: boolean }) => m.id === model)?.asleep;
  const ops: [string, string, string][] = [];
  if (s === "running") {
    if (model) ops.push(asleep ? ["wake", "Wake", "back to VRAM"] : ["sleep", "Sleep", "free VRAM, keep the process"], ["unload", "Unload", model]);
    else ops.push(["load", "Load the configured model", ""]);
    ops.push(["stop", "Stop the engine", "ends the process"]);
  } else if (s === "starting") ops.push(["stop", "Stop the engine", ""]);
  else ops.push(["start", "Start the engine", "with basalt_config.json"]);
  // one-row confirmation: the row asks, a check confirms
  const row = ([op, label, q]: [string, string, string]) => confirmOp === op
    ? `<div class="mi" style="cursor:default"><span>${esc(label)}?</span><button type="button" class="ok2" data-yes="${op}" title="Confirm">&#10003;</button></div>`
    : `<button class="mi" data-op="${op}"><span>${esc(label)}${q ? `<span class="q2">${esc(q)}</span>` : ""}</span></button>`;
  pop.innerHTML = `<div class="pp" style="top:${r.bottom + 8}px;left:${r.left}px">`
    + (S.machine ? `<div class="lab">${esc(S.machine.name)} · engine ${esc(s)}</div>${ops.map(row).join("")}<div class="hr"></div>` : "")
    + `<div class="lab">Machines</div>`
    + S.machines.map((m) => `<button class="mi" data-machine="${esc(m.id)}"><span>${esc(m.name)}<span class="q2">${esc(m.kind === "local" ? "this PC" : m.kind === "ssh" ? `ssh ${m.sshTarget}` : `${m.host}:${m.port}`)}</span></span>${m.id === S.machine?.id ? '<span class="r acc mono">current</span>' : ""}</button>`).join("")
    + `<button class="mi" data-go="machines"><span class="acc">Add a machine</span></button></div>`;
}

async function serverOp(op: string): Promise<void> {
  closePop();
  const model = loadedModel();
  const body = op === "unload" || op === "sleep" || op === "wake" ? { model } : op === "load" ? {} : undefined;
  try { await req("POST", `/m/v1/server/${op}`, body); } catch (e) { toast(errText(e)); }
  await refreshServer();
}

async function refreshServer(): Promise<void> {
  const st = await req<ServerStatus>("GET", "/m/v1/server").catch(() => null);
  if (st) { S.server = st; emit("server"); }
}

document.addEventListener("click", (e) => {
  const t = e.target as HTMLElement;
  const goEl = t.closest<HTMLElement>("[data-go]");
  if (goEl && (goEl.closest(".top") || goEl.closest("#pop"))) { go(goEl.dataset.go as Page, goEl.dataset.open ? { open: goEl.dataset.open } : undefined); return; }
  if (t.closest("#mdl")) { popover = popover === "mdl" ? null : "mdl"; confirmOp = ""; drawPop(); return; }
  if (t.closest("[data-dots]")) { popover = popover === "dots" ? null : "dots"; drawPop(); drawTop(); return; }
  if (t.closest("[data-salty]")) { toggleDrawer(); return; }
  const w = t.closest<HTMLElement>("[data-win]");
  if (w) { void api.window.control(w.dataset.win as "minimize"); return; }
  const op = t.closest<HTMLElement>("[data-op]");
  if (op) { confirmOp = op.dataset.op as string; drawPop(); return; }
  const yes = t.closest<HTMLElement>("[data-yes]");
  if (yes) { void serverOp(yes.dataset.yes as string); return; }
  const mc = t.closest<HTMLElement>("[data-machine]");
  if (mc && t.closest("#pop")) { closePop(); void selectMachine(mc.dataset.machine as string).catch((x) => toast(errText(x))); return; }
  if (popover && !t.closest(".pp")) { closePop(); drawTop(); }
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && popover) { closePop(); drawTop(); }
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "k") { e.preventDefault(); openSwitcher(); }
});

/* ---- the Salty drawer ---- */
let salty: Convo | null = null;
function saltyEmpty(): string {
  const model = loadedModel();
  if (document.body.classList.contains("onb-setup")) {
    return `<div class="greet"><img src="salty-card-rune.webp" alt="Salty, a basalt rock wizard reading a scroll"><b>Ask me anything while this downloads.</b><span>I answer from Basalt's docs until the model is ready, then from the model itself.</span>`
      + `<div class="sugg"><button type="button" class="sq" data-ask>What does the conversation cache do?</button><button type="button" class="sq" data-ask>Can I use both GPUs?</button></div></div>`;
  }
  return `<div class="greet"><img src="salty.png" alt=""><b>Ask Salty about ${esc(S.machine?.name || "this machine")}</b>`
    + (model ? "He reads the live state and Basalt's docs before he answers, and suggests config changes for you to save."
      : "No model is loaded, so Salty is in book mode: he answers from Basalt's docs alone.") + `</div>`;
}
function drawDrawerHead(): void {
  const model = loadedModel();
  html($("#drawer .dh"), `<span>Salty · ${esc(model ? `${model} on ${S.machine?.name ?? ""}` : "book mode")}</span><span class="r"><button type="button" data-snew title="New conversation">${ICON.plus}</button><button type="button" data-sclose title="Close">${ICON.close}</button></span>`);
}
function toggleDrawer(open = $("#drawer").hidden): void {
  const d = $("#drawer");
  if (open && !salty) {
    d.innerHTML = `<div class="dh"></div><div class="conv"></div>`;
    salty = new Convo($(".conv", d), {
      kind: () => "salty", book: true, sendLabel: "Ask", empty: saltyEmpty, changed: drawDrawerHead,
      // Salty's conversation is not kept: the agent holds it for this session only
      ensureChat: async () => salty?.chatId ?? ((await api.agent.request("POST", "/a/v1/chats", { ephemeral: true })) as { id: string }).id,
      placeholder: () => (loadedModel() ? `Ask Salty about ${S.machine?.name ?? "this machine"}` : "Search Basalt's docs"),
    });
    d.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      if (t.closest("[data-snew]")) salty?.clear();
      const ask = t.closest<HTMLElement>("[data-ask]");
      if (ask) void salty?.send(ask.textContent || "");
      if (t.closest("[data-sclose]")) toggleDrawer(false);
    });
  }
  d.hidden = !open;
  if (open) { drawDrawerHead(); salty?.chrome(); salty?.draw(); salty?.focus(); }
  drawTop();
}

/* ---- machines ---- */
let unsubscribe: (() => void) | null = null;

async function selectMachine(id: string): Promise<void> {
  if (S.machine?.id !== id) await api.machines.select(id);
  await loadMachines();
  await connect();
}

async function loadMachines(): Promise<void> {
  S.machines = await api.machines.list();
  S.machine = await api.machines.current();
}

let autoLocal = false;
async function connect(): Promise<void> {
  unsubscribe?.();
  unsubscribe = null;
  resetMachine();
  salty?.clear();
  if (!S.machine) {
    // a first launch on a computer with an NVIDIA GPU sets up this PC straight away; anywhere else, machines come first
    if (!autoLocal && !S.machines.length && await api.pair.gpu()) {
      autoLocal = true;
      go("first");
      const ok = await api.pair.local().then(() => true, (e) => { toast(errText(e)); return false; });
      if (ok) { await loadMachines(); return connect(); }
    }
    go("machines");
    return;
  }
  unsubscribe = api.manager.onStream(handle, (st) => { S.connected = st.state === "open"; S.streamError = st.error || ""; emit("stream"); });
  await refreshServer();
  // a machine with no engine or no model in its config starts at the setup page
  const [engine, config] = await Promise.all([
    req<{ active: string | null }>("GET", "/m/v1/engine").catch(() => null),
    req<{ text: string }>("GET", "/m/v1/config").catch(() => null),
  ]);
  const configured = !!config && /"model"\s*:/.test(config.text);
  if (!engine?.active || !configured) go("first");
  else go(S.server.state === "running" ? "chat" : "engine");
}

bindShell({ go, toast, selectMachine, loadMachines, refreshServer, salty: () => { toggleDrawer(true); return salty as Convo; } });

let footAt = 0;
onChange((why) => {
  view?.update(why);
  if (salty && !$("#drawer").hidden && (why === "state" || why === "server" || why === "setup")) {
    drawDrawerHead(); salty.chrome();
    // the greeting says what Salty can do now: book mode while the model downloads, the model once it is in
    if (!salty.turns.length && why !== "state") salty.draw();
  }
  if (why === "state" || why === "server" || why === "stream") drawTop();
  if (popover === "mdl" && why === "server") drawPop();
  const now = Date.now();
  if (now - footAt > 500 || why !== "log") { footAt = now; drawFoot(); }
});
setInterval(drawFoot, 1000);

void (async () => {
  try {
    await loadMachines();
    await connect();
  } catch (e) {
    go("machines");
    toast(errText(e));
  }
})();
