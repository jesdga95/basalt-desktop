// The renderer's shell: the sidebar (new chat, the chats by day, the server and its menu, Settings), the title bar with
// the chat's title and the Files, Changes and Salty buttons, the page in between and the one right panel.
import type { MachineInfo, MachinePeek } from "../shared/api";
import { Convo } from "./convo";
import { $, errText, esc, hs, html, ic, type Status } from "./dom";
import { api, emit, handle, loadedModel, modelComing, namesModel, onChange, req, resetMachine, S, type ServerStatus, type SetupState } from "./store";
import { chat, chatView, dayGroups } from "./views/chat";
import { engineView } from "./views/engine";
import { startPage } from "./startpage";
import { firstView } from "./views/first";
import { machinesView } from "./views/machines";
import { modelsView } from "./views/models";
import { closeMenus } from "./views/changes";
import { project } from "./views/project";
import { confirmDialog, formDialog } from "./dialog";
import { settingsView } from "./views/settings";
import { bindShell, PLACES, type Page, type Panel, type View } from "./views/view";
import { trackFullScreen } from "./fullscreen";
import { openSwitcher } from "./views/switcher";
import { PopMenu, type PMEntry } from "./popmenu";

const PAGES: Record<Page, () => View> = { first: firstView, chat: chatView, models: modelsView, engine: engineView, machines: machinesView, settings: settingsView };

/** A place's name as the app and Salty both call it (shared/places.json). */
const place = (id: Page | Panel): string => PLACES.find((p) => p.id === id)?.name ?? id;
const app = $("#app");
const mac = api.window.platform === "darwin";
app.innerHTML = `<div class="dragbar"></div><div class="win">`
  + `<aside class="side"><div class="shead"><img class="logo" src="icon.svg" alt=""><span class="word">Basalt</span><button type="button" class="icon" data-side aria-label="Hide sidebar" title="Hide sidebar (${mac ? "Cmd" : "Ctrl"}+B)">${ic("side")}</button></div>`
  + `<nav class="nav"><button type="button" id="new">${ic("plusc")}New chat</button><button type="button" data-go="models">${ic("cube")}${place("models")}</button><button type="button" data-go="engine">${ic("gauge")}${place("engine")}</button></nav><div class="grow" id="chats"></div>`
  + `<div class="mwrap"><div class="pm" id="mmenu" hidden></div><div class="srv"><button type="button" class="machine" id="machine"></button>`
  + `<button type="button" class="icon" id="cog" aria-label="${place("settings")}" title="${place("settings")}">${ic("gear")}</button></div></div></aside>`
  + `<div class="top"><button type="button" class="icon topside" data-side aria-label="Show sidebar" title="Show sidebar (${mac ? "Cmd" : "Ctrl"}+B)">${ic("side")}</button><button type="button" class="btn bare" id="skip">Skip for now</button><div class="title" id="ttl"></div><div class="tools" id="tools">`
  + `<button type="button" class="icon" data-p="files" aria-label="${place("files")}" title="${place("files")}">${ic("folder")}</button>`
  + `<button type="button" class="icon" data-p="changes" aria-label="${place("changes")}" title="${place("changes")}">${ic("branch")}</button>`
  + `<button type="button" class="icon" data-p="salty" aria-label="Salty" title="Salty">${ic("hex")}</button></div></div>`
  + `<section class="main"><div class="view" id="view"></div></section>`
  + `<aside class="panel">`
  + `<div class="pane" id="p-files"><div class="ptop"><div class="t"></div><button type="button" class="icon" data-fadd aria-label="Add to chat" title="Add to chat" hidden>${ic("plus")}</button></div><div class="pbody"></div></div>`
  + `<div class="pane" id="p-changes"><div class="ptop"><div class="t"></div></div><div class="pbody"></div><div class="pfoot" hidden></div></div>`
  + `<div class="pane spanel" id="drawer"><div class="ptop"><div class="t"></div><button type="button" class="icon" data-snew aria-label="New conversation" title="New conversation" hidden>${ic("plus")}</button></div><div class="sconv"></div></div>`
  + `</aside></div>`
  + (mac ? "" : `<div class="wc"><i class="wsep"></i><button type="button" data-win="minimize" aria-label="Minimize" title="Minimize">${ic("min")}</button><button type="button" data-win="maximize" aria-label="Maximize" title="Maximize">${ic("max")}</button><button type="button" data-win="close" aria-label="Close" title="Close">${ic("x")}</button></div>`)
  + `<div class="lb" id="lb"><img alt=""></div><div id="toast"></div>`;
document.body.classList.toggle("wc-on", !mac);
document.body.classList.toggle("mac", mac);
trackFullScreen(api.window, document.body);
const SIDE = "basalt.sidebar-off";
/** Puts the sidebar away or brings it back, and keeps the choice for the next start. */
function setSide(off: boolean): void {
  $(".win").classList.toggle("side-off", off);
  localStorage.setItem(SIDE, off ? "1" : "0");
}
setSide(localStorage.getItem(SIDE) === "1");
project.bind($("#p-files"), $("#p-changes"));

let page: Page = "machines";
let view: View | null = null;
let panel: Panel | null = null;
/** Files or Changes, put away while a server page shows, to come back with the chat. */
let parked: Panel | null = null;

function go(p: Page, arg?: unknown): void {
  // the welcome may open before this PC is paired: it shows what is happening until the pairing ends
  if (!S.machine && p !== "machines" && p !== "first") p = "machines";
  if (p === "chat") {
    const a = arg as { open?: string; fresh?: boolean } | undefined;
    if (a?.open) chat().open(a.open);
    else if (a?.fresh) chat().fresh();
  }
  view?.unmount?.();
  page = p;
  document.body.dataset.page = p;
  const el = $("#view");
  el.innerHTML = "";
  // the chat is kept across pages; the others are drawn fresh each time
  view = PAGES[p]();
  el.appendChild(view.el);
  view.mount?.(arg);
  closeMenu();
  // Files and Changes belong to a chat's folder: a server page puts them away, the chat brings them back
  if (p !== "chat" && (panel === "files" || panel === "changes")) { parked = panel; setPanel(null); }
  else if (p === "chat" && parked) { const back = parked; parked = null; if (!panel) setPanel(back); }
  else chrome();
}

function toast(message: string, ok = false): void {
  const t = $("#toast");
  t.innerHTML = `<div class="toast">${ok ? esc(message) : `<b>That did not work.</b> ${esc(message)}`}</div>`;
  setTimeout(() => { if (t.textContent?.includes(message)) t.innerHTML = ""; }, ok ? 2500 : 9000);
}

/* ---- the title bar and the sidebar ---- */
function chrome(): void {
  const c = chat();
  // a chat's title, then its folder in the quiet colour
  const folder = page === "chat" ? c.cur().folder?.name ?? "" : "", title = page === "chat" ? c.title() : "";
  $("#ttl").innerHTML = `${title ? `<span class="tt">${esc(title)}</span>` : ""}${folder ? `<span class="in">${esc(folder)}</span>` : ""}`;
  $("#ttl").title = [title, c.cur().folder?.path].filter(Boolean).join(" · ");
  // the Changes button holds its count only when there is one: with none it is a square icon button
  const n = project.count(), cb = $("#tools").querySelector<HTMLElement>('[data-p="changes"]') as HTMLElement;
  const num = cb.querySelector(".cnum");
  if (!n) num?.remove();
  else if (num) num.textContent = String(n);
  else cb.insertAdjacentHTML("beforeend", `<span class="cnum">${n}</span>`);
  cb.setAttribute("aria-label", n ? `${place("changes")}, ${n} changed` : place("changes"));
  $("#tools").querySelectorAll<HTMLElement>("[data-p]").forEach((b) => {
    b.setAttribute("aria-pressed", String(b.dataset.p === panel));
    // Files and Changes show only with a chat; the server pages keep Salty alone
    if (b.dataset.p !== "salty") b.hidden = page !== "chat";
  });
  document.querySelectorAll<HTMLElement>(".nav [data-go]").forEach((b) => { if (b.dataset.go === page) b.setAttribute("aria-current", "page"); else b.removeAttribute("aria-current"); });
  const cur = page === "chat" ? c.cur().id : undefined;
  html($("#chats"), dayGroups(c.list()).map((g) => `<div class="group">${g.label}</div>`
    + g.chats.map((x) => `<div class="crow"><button type="button" class="chat" data-chat="${esc(x.id)}" title="${esc(x.title)}"${x.id === cur ? ' aria-current="true"' : ""}>${esc(x.title)}</button>`
      + `<button type="button" class="cdots" data-cmenu="${esc(x.id)}" aria-haspopup="true" aria-expanded="${document.querySelector(`.ctx [data-del="${CSS.escape(x.id)}"]`) ? "true" : "false"}" aria-label="More for ${esc(x.title)}">${ic("dots")}</button></div>`).join("")).join(""));
  drawMachine();
}

/** The current server's status as the hexagon says it. */
function status(): Status {
  if (!S.machine) return "idle";
  if (S.streamError && !S.connected) return "offline";
  const s = S.server.state;
  if (s === "failed") return "offline";
  if (s === "starting" || modelComing()) return "starting";
  if (s === "running" && loadedModel()) return "ready";
  return "idle";
}

const peeks = new Map<string, MachinePeek>();
const peekStatus = (p: MachinePeek | undefined): Status => (!p ? "starting" : p.state === "running" ? (p.model ? "ready" : "idle") : p.state === "starting" ? "starting" : p.state === "stopped" ? "idle" : "offline");
const machineIcon = (m: MachineInfo): string => ic(m.kind === "local" ? "laptop" : "server");

function drawMachine(): void {
  const m = S.machine;
  $("#machine").innerHTML = m ? `${machineIcon(m)}<b><span>${esc(m.name)}</span>${hs(status())}</b>` : `${ic("server")}<b><span>No server</span>${hs("idle")}</b>`;
  menu.redraw();
}

let gpuHere = false;
/** The server menu's rows: every server with a check on the current one and its status, then the ways to add one. */
function menuEntries(): PMEntry[] {
  const servers: PMEntry[] = S.machines.map((m) => {
    const cur = m.id === S.machine?.id;
    return { id: `m:${m.id}`, label: m.name, icon: m.kind === "local" ? "laptop" : "server", check: cur, end: hs(cur ? status() : peekStatus(peeks.get(m.id))) };
  });
  return [{ label: "Servers" }, ...servers, { sep: true },
    ...(gpuHere && !S.machines.some((m) => m.kind === "local") ? [{ id: "local", label: "Use this PC", icon: "laptop" as const }] : []),
    { id: "add", label: "Add server", icon: "plus" }];
}

const menu = new PopMenu({
  menu: $("#mmenu"), trigger: $("#machine"), label: "Servers", entries: menuEntries,
  pick: (id) => {
    if (id === "add") go("machines", "add");
    else if (id === "local") void api.pair.local().then((m) => selectMachine(m.id), (x) => toast(errText(x)));
    else if (id.slice(2) !== S.machine?.id) void selectMachine(id.slice(2)).catch((x) => toast(errText(x)));
  },
  opened: () => {
    for (const m of S.machines) {
      if (m.id === S.machine?.id) continue;
      void api.machines.peek(m.id).then((p) => { peeks.set(m.id, p); menu.redraw(); });
    }
  },
});

const closeMenu = (): void => menu.hide(false);

/* ---- the right panel ---- */
function setPanel(p: Panel | null): void {
  panel = p;
  $(".win").classList.toggle("panel-on", !!p);
  document.querySelectorAll(".pane").forEach((x) => x.classList.toggle("on", x.id === (p === "salty" ? "drawer" : `p-${p}`)));
  if (p === "salty") openSalty();
  if (p === "files" || p === "changes") void project.refresh();
  chrome();
}

/* ---- a chat's menu: right-click a chat to delete it ---- */
/** A chat's menu, under its ⋯: Rename and Delete, each asked in the dialog. */
function chatMenu(dots: HTMLElement, keyboard: boolean): void {
  closeMenus();
  const id = dots.dataset.cmenu as string, r = dots.getBoundingClientRect();
  const m = document.createElement("div");
  m.className = "ctx";
  m.style.left = `${Math.min(r.right - 200, innerWidth - 210)}px`;
  m.style.top = `${Math.min(r.bottom + 4, innerHeight - 100)}px`;
  m.innerHTML = `<button type="button" data-ren="${esc(id)}">${ic("edit")}<span>Rename</span></button><button type="button" data-del="${esc(id)}">${ic("trash")}<span>Delete</span></button>`;
  document.body.appendChild(m);
  dots.setAttribute("aria-expanded", "true");
  if (keyboard) m.querySelector("button")?.focus();
}

document.addEventListener("click", (e) => {
  const t = e.target as HTMLElement;
  const ctx = document.querySelector(".ctx");
  const dots = t.closest<HTMLElement>("[data-cmenu]");
  if (dots) { e.stopPropagation(); if (dots.getAttribute("aria-expanded") === "true") closeMenus(); else chatMenu(dots, (e as MouseEvent).detail === 0); return; }
  const ren = t.closest<HTMLElement>("[data-ren]");
  if (ren) {
    closeMenus();
    const id = ren.dataset.ren as string, title = chat().list().find((c) => c.id === id)?.title || "";
    void formDialog({ title: "Rename this chat", text: "The name shows in the sidebar and the title bar.", fields: [{ name: "title", label: "Name", value: title }], yes: "Rename",
      check: (v) => (v.title ? "" : "Give it a name.") }).then((v) => { if (v) void chat().rename(id, v.title).catch((x) => toast(errText(x))); });
    return;
  }
  const del = t.closest<HTMLElement>("[data-del]");
  if (del) {
    closeMenus();
    const id = del.dataset.del as string, title = chat().list().find((c) => c.id === id)?.title || "this chat";
    void confirmDialog({ title: "Delete this chat?", text: `"${title}" and its replies are deleted. Files it changed stay as they are.`, yes: "Delete", danger: true })
      .then((yes) => { if (yes) void chat().remove(id).catch((x) => toast(errText(x))); });
    return;
  }
  if (ctx && !t.closest(".ctx")) closeMenus();
  if (t.closest("#new")) { go("chat", { fresh: true }); return; }
  // out of the onboarding to the app, as it is; the welcome comes back until a model runs
  if (t.closest("#skip")) { go("chat"); return; }
  const c = t.closest<HTMLElement>("[data-chat]");
  if (c) { go("chat", { open: c.dataset.chat }); return; }
  if (t.closest("#cog")) { go("settings"); return; }
  const nav = t.closest<HTMLElement>(".nav [data-go]");
  if (nav) { go(nav.dataset.go as Page); return; }
  const p = t.closest<HTMLElement>("[data-p]");
  if (p) { const want = p.dataset.p as Panel; setPanel(panel === want ? null : want); return; }
  if (t.closest("[data-side]")) { setSide(!$(".win").classList.contains("side-off")); return; }
  const w = t.closest<HTMLElement>("[data-win]");
  if (w) { void api.window.control(w.dataset.win as "minimize"); return; }
  if (t.closest("#lb")) $("#lb").classList.remove("on");
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    // Escape puts away what is on top: a menu, the lightbox, else the open panel (unless a dialog or a stop took the key)
    const top = menu.isOpen || !!document.querySelector(".ctx") || $("#lb").classList.contains("on");
    closeMenu(); closeMenus(); $("#lb").classList.remove("on");
    if (!top && !e.defaultPrevented && !document.querySelector(".dlg")) setPanel(null);
  }
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "k") { e.preventDefault(); openSwitcher(); }
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "b") { e.preventDefault(); setSide(!$(".win").classList.contains("side-off")); }
});

/* ---- Salty ---- */
let salty: Convo | null = null;
/** Salty's two greeting suggestions, picked by the agent from the live state each time his panel opens fresh. */
let suggested: string[] = [];
function suggest(): void {
  void api.agent.request("POST", "/a/v1/salty/suggest", {}, true).then((r) => {
    suggested = (r as { suggestions: string[] }).suggestions;
    if (salty && !salty.turns.length) salty.draw();
  }, () => undefined);
}
/** Whether the paired server has an engine to start, read when Salty's panel opens without a model; null until known. */
let engineInstalled: boolean | null = null;
let saltyModel = "";
function saltyEmpty(): string {
  const where = S.machine?.name ?? "a server";
  if (!loadedModel()) {
    const none = S.hasModel === false;
    const start = S.machine && !none && S.server.state !== "running" && S.server.state !== "starting" && engineInstalled;
    if (none) return `<div class="hi"><img src="salty-card-rune.webp" alt="Salty, a basalt rock wizard reading a scroll"><p>Salty needs a model. The server needs a model before it can start. Add one on the Models page.</p><button type="button" class="btn" data-sgo="models">Open Models</button></div>`;
    return `<div class="hi"><img src="salty-card-rune.webp" alt="Salty, a basalt rock wizard reading a scroll"><p>Salty needs a model running on ${esc(where)}.</p>`
      + (start ? `<button type="button" class="btn" data-sstart>Start the engine</button>` : "") + `</div>`;
  }
  return `<div class="hi"><img src="salty-card-rune.webp" alt="Salty, a basalt rock wizard reading a scroll"><h3>Ask me about Basalt.</h3>`
    + `<p>I read the live state of ${esc(S.machine?.name ?? "this server")} and Basalt's docs, and suggest config changes for you to save.</p>`
    + suggested.map((q) => `<button type="button" class="sq" data-ask>${esc(q)}</button>`).join("") + `</div>`;
}
function openSalty(): void {
  const d = $("#drawer");
  if (!salty) {
    salty = new Convo($(".sconv", d), {
      kind: () => "salty", own: true, empty: saltyEmpty, changed: saltyNew,
      // Salty's conversation is not kept: the agent holds it for this session only
      ensureChat: async () => salty?.chatId ?? ((await api.agent.request("POST", "/a/v1/chats", { ephemeral: true })) as { id: string }).id,
      placeholder: () => "Ask Salty",
    });
    d.addEventListener("click", (e) => {
      const ask = (e.target as HTMLElement).closest<HTMLElement>("[data-ask]");
      if (ask) void salty?.send(ask.textContent || "");
      const sgo = (e.target as HTMLElement).closest<HTMLElement>("[data-sgo]");
      if (sgo) go(sgo.dataset.sgo as "models");
      const st = (e.target as HTMLElement).closest<HTMLButtonElement>("[data-sstart]");
      if (st) { st.disabled = true; st.innerHTML = `${hs("starting")}Starting`; void req("POST", "/m/v1/server/start").catch((x) => toast(errText(x))).then(() => refreshServer()); }
      if ((e.target as HTMLElement).closest("[data-snew]")) resetSalty();
    });
  }
  if (!salty.turns.length) suggest();
  salty.chrome(); salty.draw(); salty.focus(); saltyNew();
  if (S.machine && !loadedModel()) void req<{ active: string | null }>("GET", "/m/v1/engine").then((r) => { engineInstalled = !!r.active; if (!salty?.turns.length) salty?.draw(); }, () => undefined);
}
/** Salty's + shows once his conversation has a question in it. */
function saltyNew(): void { $("#drawer [data-snew]").hidden = !salty?.turns.length; }
/** A fresh conversation with Salty: the old one is stopped and dropped from the agent, and his greeting is back. Its runtime
 * keeps one conversation's state, which the next question replaces (keeping the system prompt they share). */
function resetSalty(): void {
  if (!salty) return;
  const old = salty.chatId;
  if (salty.streaming) salty.stop();
  if (old) void api.agent.request("DELETE", `/a/v1/chats/${old}`).catch((x: Error) => toast(x.message));
  salty.load(null, []);
  suggest();
  saltyNew(); salty.focus();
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
  peeks.clear();
  // Salty starts over on another server
  salty?.clear();
  chrome();
  if (!S.machine) {
    // a first launch on a computer with an NVIDIA GPU sets up this PC straight away; anywhere else, machines come first
    if (!autoLocal && !S.machines.length && gpuHere) {
      autoLocal = true;
      go("first");
      const ok = await api.pair.local().then(() => true, (e) => { toast(errText(e)); return false; });
      if (ok) { await loadMachines(); return connect(); }
    }
    go("machines");
    return;
  }
  unsubscribe = api.manager.onStream(handle, (st) => { S.connected = st.state === "open"; S.streamError = st.error || ""; emit("stream"); });
  // a machine with no engine or no model in its config starts at the setup page; the three calls go out together
  const [, engine, config, setup] = await Promise.all([
    refreshServer(),
    req<{ active: string | null }>("GET", "/m/v1/engine").catch(() => null),
    req<{ text: string }>("GET", "/m/v1/config").catch(() => null),
    req<SetupState>("GET", "/m/v1/setup").catch(() => null),
  ]);
  const configured = !!config && namesModel(config.text);
  if (config) { S.hasModel = configured; emit("configured"); }
  go(startPage(engine?.active, configured, setup, S.server.state === "running"));
  void chat().loadList();
}

async function refreshServer(): Promise<void> {
  const st = await req<ServerStatus>("GET", "/m/v1/server").catch(() => null);
  if (st) { S.server = st; emit("server"); }
}

project.attach = (name, text) => { chat().convo.attachText(name, text); if (page !== "chat") go("chat"); };
project.changed = () => chrome();

bindShell({ go, toast, selectMachine, loadMachines, refreshServer, salty: () => { setPanel("salty"); return salty as Convo; }, panel: setPanel, current: () => ({ page, panel }), chrome });

onChange((why) => {
  view?.update(why);
  if (salty && panel === "salty" && (why === "state" || why === "server" || why === "setup" || why === "configured")) {
    salty.chrome();
    // the greeting names the server Salty reads, and says when there is no model to answer
    const m = loadedModel(), changed = m !== saltyModel;
    saltyModel = m;
    // a model that comes or goes changes what is worth asking: fresh suggestions for an empty conversation
    if (changed && !salty.turns.length) suggest();
    if (!salty.turns.length && (why !== "state" || changed)) salty.draw();
  }
  if (why === "state" || why === "server" || why === "stream") drawMachine();
});

/** Show the app: the current server's page, or the welcome when there is none. */
async function begin(): Promise<void> {
  try {
    gpuHere = await api.pair.gpu().catch(() => false);
    await loadMachines();
    await connect();
  } catch (e) {
    go("machines");
    toast(errText(e));
  }
}

void begin();
