// Chat: conversations kept on this computer, grouped by folder. A chat in a folder works in it: the model gets the
// folder's tools (writes and commands wait for approval) and the files and git panel sits beside it.
import type { ChatFolder, ChatSummary } from "../../shared/api";
import type { Turn } from "../agent";
import { Convo, shortTitle } from "../convo";
import { errText, esc, html, ICON, num } from "../dom";
import { api, loadedModel, modelComing, req, reqOn, S } from "../store";
import { workAgent } from "../work";
import { page, shell, type View } from "./view";
import { WorkPanel } from "./workpanel";

interface Open { id?: string; title: string; folder: ChatFolder | null; turns: Turn[]; named?: boolean }

const titleOf = (turns: Turn[]): string => (turns.find((t) => t.role === "user")?.content || "New chat").replace(/\s+/g, " ").slice(0, 60);

/** Chats grouped by folder (in first-seen order, newest chat first), then the chats without one. */
export function groups(list: ChatSummary[]): { folder: ChatFolder | null; chats: ChatSummary[] }[] {
  const out: { folder: ChatFolder | null; chats: ChatSummary[] }[] = [];
  for (const c of list) {
    const key = c.folder ? `${c.folder.machine}/${c.folder.id}` : "";
    let g = out.find((x) => (x.folder ? `${x.folder.machine}/${x.folder.id}` : "") === key);
    if (!g) { g = { folder: c.folder, chats: [] }; out.push(g); }
    g.chats.push(c);
  }
  return [...out.filter((g) => g.folder), ...out.filter((g) => !g.folder)];
}

/** Set once the first reply ever has been shown with its speed. */
const FIRST_REPLY = "basalt.firstReply";
const firstReply = (): boolean => !localStorage.getItem(FIRST_REPLY);
/** Prompts for the very first reply: long enough to show the speed, short to pick. */
const READY = [
  "Write a 600-word short story about a lighthouse keeper who finds a radio",
  "Explain how a GPU runs a transformer, step by step",
  "Plan three days in Kyoto for someone who loves food",
];

export function chatView(): View {
  const el = page("chat", `<aside class="chats"><div class="hd"><span class="lbl">Chats</span><span><button type="button" data-newin title="New chat in a folder">${ICON.folder}</button><button type="button" data-new title="New chat">${ICON.plus}</button></span></div><div class="pick" hidden></div><div class="list"></div></aside>`
    + `<section class="conv"><div class="ch"></div><div class="body conv"></div></section><aside class="wp" hidden></aside>`);
  const list = el.querySelector(".list") as HTMLElement, head = el.querySelector(".ch") as HTMLElement, pick = el.querySelector(".pick") as HTMLElement;
  const panel = new WorkPanel(el.querySelector(".wp") as HTMLElement);
  panel.onRules = () => convo.chrome();
  let chats: ChatSummary[] = [];
  let cur: Open = { title: "New chat", folder: null, turns: [] };
  let picking = { path: "", error: "", busy: false };

  const convo = new Convo(el.querySelector(".body") as HTMLElement, {
    agent: () => (cur.folder ? workAgent(cur.folder) : null),
    placeholder: () => (loadedModel() ? `Message ${loadedModel()}` : modelComing() ? "Type now; it sends when the model is ready" : S.server.state === "running" ? "No model is loaded" : "Start the engine to chat"),
    empty: () => {
      const model = loadedModel();
      if (model && cur.folder) return `<div class="empty"><h2>${esc(cur.folder.name)}</h2>${esc(model)} works in ${esc(cur.folder.path)}: it reads and searches freely, and asks before it edits a file or runs a command.</div>`;
      if (model && firstReply()) {
        return `<div class="firstp"><div class="eyebrow">${esc(model)} is loaded on ${esc(S.machine?.name ?? "this PC")}</div><h1>Ready. Pick something<br>to watch it <em>fly.</em></h1>`
          + `<div class="prompts">${READY.map((p) => `<button type="button" data-prompt="${esc(p)}">${esc(p)}</button>`).join("")}</div><p class="note">Or type your own below.</p></div>`;
      }
      if (model) return `<div class="empty"><h2>${esc(model)}</h2>Running on ${esc(S.machine?.name ?? "")}. Ask anything; replies stream as they are written.</div>`;
      const coming = modelComing();
      if (coming) return `<div class="empty"><h2>${esc(coming.name || "The model")} is loading${coming.percent != null ? `, ${Math.round(coming.percent)}%` : ""}</h2>You can type your first message now; it goes as soon as the model is ready.</div>`;
      if (S.server.state === "running") return `<div class="empty"><h2>No model is loaded</h2>The engine runs without a model. Load one from the model menu at the top.<button type="button" class="btn" data-engine>Open the Engine page</button></div>`;
      return `<div class="empty"><h2>The engine is not running</h2>Start it here; you can type your first message while the model loads.<div class="act"><button type="button" class="btn" data-start>Start the engine</button><button type="button" class="btn q" data-engine>Open the Engine page</button></div></div>`;
    },
    changed: () => { drawHead(); if (!convo.streaming) void save(); void panel.refresh(); },
    speed: () => firstReply() && !cur.folder,
    spoke: () => localStorage.setItem(FIRST_REPLY, "1"),
    branch: (turns) => { show({ title: "", folder: cur.folder, turns }); void save(); shell.toast("Branched into a new chat."); },
  });
  convo.turns = cur.turns;

  async function save(): Promise<void> {
    if (!cur.turns.length) return;
    if (!cur.named) cur.title = titleOf(cur.turns);
    const c = cur;
    const rec = await api.chats.put({ id: c.id, title: c.title, folder: c.folder, turns: c.turns, named: c.named });
    c.id = rec.id;
    await loadList();
    if (!c.named && c.turns.some((t) => t.role === "assistant" && t.content)) void name(c);
  }

  /** A short title for a chat, written by the loaded model once its first reply is in; the first question stays the
   * title when no model answers. */
  async function name(c: Open): Promise<void> {
    c.named = true;
    const title = await shortTitle(c.turns).catch(() => "");
    if (!title) return;
    c.title = title;
    await api.chats.put({ id: c.id, title, folder: c.folder, turns: c.turns, named: true });
    if (c === cur) drawHead();
    await loadList();
  }

  async function loadList(): Promise<void> {
    chats = await api.chats.list();
    drawList();
  }

  function drawList(): void {
    const machine = (id: string) => (id === S.machine?.id ? (S.machine?.kind === "local" ? "this PC" : S.machine.name) : S.machines.find((m) => m.id === id)?.name || "gone");
    const item = (c: ChatSummary) => `<button type="button" class="it${c.id === cur.id ? " on" : ""}" data-chat="${esc(c.id)}" title="${esc(c.title)}">${esc(c.title)}</button>`;
    html(list, groups(chats).map((g) => g.folder
      ? `<div class="fg"><span class="fi">${ICON.folder}</span><span class="fn">${esc(g.folder.name)}</span><span class="fm">${esc(machine(g.folder.machine))}</span></div><div class="fc">${g.chats.map(item).join("")}</div>`
      : `${chats.some((c) => c.folder) ? `<div class="fg"><span class="fn dim">Without a folder</span></div>` : ""}<div class="fc">${g.chats.map(item).join("")}</div>`).join("")
      + (!cur.id ? `<div class="fc"><button type="button" class="it on">${esc(cur.folder ? `New chat in ${cur.folder.name}` : "New chat")}</button></div>` : ""));
  }

  /** This PC's Manager, when it is paired: folders on this computer are served by it, whatever runs the model. */
  const thisPc = () => S.machines.find((m) => m.kind === "local");

  function drawPick(): void {
    pick.hidden = !picking.path && !picking.error && pick.dataset.on !== "1";
    if (pick.hidden) return;
    const pc = thisPc(), remote = S.machine && S.machine.kind !== "local" ? S.machine : null;
    html(pick, `<div class="fld"><input data-path placeholder="the folder's full path" value="${esc(picking.path)}" spellcheck="false"></div>`
      + `<div class="act">${pc ? `<button type="button" class="btn q" data-browse>Browse</button>` : ""}`
      + (pc ? `<button type="button" class="btn" data-openf="${esc(pc.id)}" ${picking.busy ? "disabled" : ""}>Open on this PC</button>` : "")
      + (remote ? `<button type="button" class="btn${pc ? " q" : ""}" data-openf="${esc(remote.id)}" ${picking.busy ? "disabled" : ""}>Open on ${esc(remote.name)}</button>` : "")
      + `<button type="button" class="btn q" data-cancelf>Cancel</button></div>`
      + (picking.error ? `<div class="err-line">${esc(picking.error)}</div>` : ""));
  }

  function drawHead(): void {
    const model = loadedModel();
    const ctx = num(S.frame?.engine?.max_context) ? (S.frame?.engine?.max_context as number) : 0;
    const fm = cur.folder ? S.machines.find((m) => m.id === cur.folder?.machine) : undefined;
    const where = cur.folder ? `${cur.folder.path} · tools on ${fm?.kind === "local" ? "this PC" : fm?.name || "a machine no longer paired"}` : `${S.machine?.name ?? ""}${model ? ` · ${model}` : ""}`;
    const title = cur.turns.length ? (cur.named ? cur.title : titleOf(cur.turns)) : cur.folder ? `New chat in ${cur.folder.name}` : "New chat";
    html(head, `<b title="${esc(title)}">${esc(title)}</b><span class="dim mono" style="font-size:12px">${esc(where)}</span>`
      + `<span class="r">${ctx ? `context ${ctx >= 1000 ? `${Math.round(ctx / 1000)}K` : ctx}` : ""}</span>`
      + (cur.id ? `<button type="button" class="btn q" data-delchat>Delete</button>` : ""));
  }

  function show(o: Open): void {
    cur = o;
    convo.load(cur.turns); drawHead(); drawList();
    void panel.show(cur.folder);
    // a chat saved before titles were written gets one the first time it opens with a model loaded
    if (o.id && !o.named && loadedModel() && o.turns.some((t) => t.role === "assistant" && t.content)) void name(o);
  }

  /** Open the typed folder on `machine` (this PC's Manager by default, else the current machine). */
  async function openFolder(machine = thisPc()?.id ?? S.machine?.id): Promise<void> {
    const path = picking.path.trim();
    if (!path) { picking.error = "Type the folder's full path."; drawPick(); return; }
    if (!machine) { picking.error = "Pair a machine first."; drawPick(); return; }
    picking.busy = true; picking.error = ""; drawPick();
    try {
      const f = await reqOn<{ id: string; path: string; name: string }>(machine, "POST", "/m/v1/folders", { path });
      picking = { path: "", error: "", busy: false }; pick.dataset.on = ""; drawPick();
      show({ title: "", folder: { machine, id: f.id, name: f.name, path: f.path }, turns: [] });
      convo.focus();
    } catch (e) {
      picking.busy = false; picking.error = errText(e); drawPick();
    }
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-engine]")) { shell.go("engine"); return; }
    const prompt = t.closest<HTMLElement>("[data-prompt]");
    if (prompt) {
      // the first reply writes its answer straight away, without a thought first, so the speed shows in the text
      const think = convo.think;
      convo.think = false;
      void convo.send(prompt.dataset.prompt as string, []).finally(() => { convo.think = think; convo.chrome(); });
      return;
    }
    const start = t.closest<HTMLButtonElement>("[data-start]");
    if (start) {
      start.disabled = true; start.textContent = "Starting";
      void req("POST", "/m/v1/server/start").catch((e) => shell.toast(errText(e))).then(() => shell.refreshServer());
      return;
    }
    if (t.closest("[data-new]")) { void leave().then(() => { show({ title: "", folder: null, turns: [] }); convo.focus(); }); return; }
    if (t.closest("[data-newin]")) { pick.dataset.on = "1"; drawPick(); (pick.querySelector("input") as HTMLInputElement | null)?.focus(); return; }
    if (t.closest("[data-cancelf]")) { picking = { path: "", error: "", busy: false }; pick.dataset.on = ""; drawPick(); return; }
    if (t.closest("[data-browse]")) { void api.pickFolder().then((p) => { if (p) { picking.path = p; void openFolder(); } }); return; }
    const del = t.closest<HTMLElement>("[data-delchat]");
    if (del && cur.id && !convo.streaming) {
      // one row: the button asks, a second click deletes
      if (!del.dataset.armed) { del.dataset.armed = "1"; del.textContent = "Delete this chat?"; return; }
      void api.chats.remove(cur.id).then(async () => { show({ title: "", folder: cur.folder, turns: [] }); await loadList(); }, (x) => shell.toast(errText(x)));
      return;
    }
    const of = t.closest<HTMLElement>("[data-openf]");
    if (of) { void openFolder(of.dataset.openf); return; }
    const c = t.closest<HTMLElement>("[data-chat]");
    if (c?.dataset.chat) openChat(c.dataset.chat);
  });

  /** Before showing another chat: a reply still streaming stops, and the chat it belongs to is saved with it. */
  async function leave(): Promise<void> {
    if (!convo.streaming) return;
    convo.stop();
    await convo.idle();
    await save();
  }

  function openChat(id: string): void {
    if (id === cur.id) return;
    void leave().then(() => api.chats.get(id)).then((r) => show({ id: r.id, title: r.title, folder: r.folder, turns: r.turns as Turn[], named: r.named }), (x) => shell.toast(errText(x)));
  }
  el.addEventListener("input", (e) => { const t = e.target as HTMLInputElement; if (t.dataset.path !== undefined) picking.path = t.value; });
  el.addEventListener("keydown", (e) => { if ((e.target as HTMLElement).dataset.path !== undefined && e.key === "Enter") void openFolder(); });

  drawHead();
  void loadList();
  return {
    el,
    mount: (arg) => {
      const a = arg as { open?: string; fresh?: boolean } | undefined;
      if (a?.open) openChat(a.open);
      else if (a?.fresh) void leave().then(() => show({ title: "", folder: null, turns: [] }));
      convo.focus();
    },
    update(why) {
      if (why === "state" || why === "server") { convo.chrome(); drawHead(); if (!convo.turns.length) convo.draw(); }
    },
    unmount: () => convo.stop(),
    foot: () => {
      const live = S.frame?.live || {}, slots = S.frame?.slots || [];
      const busy = Array.isArray(slots) ? slots.filter((s: { is_processing?: boolean }) => s.is_processing).length : 0;
      const total = live.slots?.total ?? (Array.isArray(slots) ? slots.length : 0);
      const rate = num(live.tok_s) && live.tok_s > 0 ? `${live.tok_s.toFixed(1)} tok/s` : "";
      return `<span>${new Date().toTimeString().slice(0, 8)}</span><span>${esc(S.machine?.name ?? "")}</span><span>${esc(live.state || S.server.state)}</span><span>${esc(rate)}</span>`
        + `<span class="r">${total ? `${busy} of ${total} slot${total === 1 ? "" : "s"} busy · ${live.queued ?? 0} queued` : ""}</span>`;
    },
  };
}
