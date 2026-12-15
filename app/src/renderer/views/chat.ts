// The chat: one conversation at a time, kept on this computer by the agent. Every chat works in a folder, picked before
// its first message (a recent one or the system's folder dialog) and fixed after it; the model gets the folder's tools,
// and edits and commands go by the composer's mode.
// The chat is made once and kept, so the conversation stays as it was while pages come and go.
import type { ChatFolder, ChatSummary } from "../../shared/api";
import { Convo } from "../convo";
import { errText, esc, hs, ic } from "../dom";
import { pick } from "../picker";
import type { Mode } from "../rows";
import { api, loadedModel, modelComing, req, S } from "../store";
import type { Turn } from "../turns";
import { project } from "./project";
import { page, shell, type View } from "./view";

/** A conversation as the agent holds it. */
export interface Open { id?: string; title: string; folder: ChatFolder | null; turns: Turn[]; named?: boolean; streaming?: boolean }

const titleOf = (turns: Turn[]): string => (turns.find((t) => t.role === "user")?.content || "New chat").replace(/\s+/g, " ").slice(0, 60);

/** Chats by when they last changed: today, yesterday, earlier (newest first within each, as the agent lists them). */
export function dayGroups(list: ChatSummary[], now = new Date()): { label: string; chats: ChatSummary[] }[] {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const yesterday = today - 86_400_000;
  const out = [{ label: "Today", chats: [] as ChatSummary[] }, { label: "Yesterday", chats: [] as ChatSummary[] }, { label: "Earlier", chats: [] as ChatSummary[] }];
  for (const c of list) out[c.updated >= today ? 0 : c.updated >= yesterday ? 1 : 2].chats.push(c);
  return out.filter((g) => g.chats.length);
}

/** How edits and commands go, kept for every chat: Ask for edits until the user picks Auto. */
const MODE = "basalt.mode";

export interface Chat {
  view: View;
  convo: Convo;
  list(): ChatSummary[];
  cur(): Open;
  /** The title bar's words: the chat's title, empty for a new chat. */
  title(): string;
  open(id: string): void;
  fresh(): void;
  rename(id: string, title: string): Promise<void>;
  remove(id: string): Promise<void>;
  /** Give the chat its project folder, picked by path. */
  setFolder(path: string): Promise<void>;
  loadList(): Promise<void>;
}

let one: Chat | null = null;

/** The chat, made on first use. */
export function chat(): Chat {
  return one ?? (one = makeChat());
}

export const chatView = (): View => chat().view;

function makeChat(): Chat {
  const el = page("view chatv");
  let chats: ChatSummary[] = [];
  let cur: Open = { title: "", folder: null, turns: [] };
  /** The folders chats worked in, the most recent first, as the agent keeps them (folders.json); never a scan. */
  let recent: ChatFolder[] = [];

  const convo = new Convo(el, {
    kind: () => (cur.folder ? "work" : "none"),
    folder: () => cur.folder?.name ?? "",
    openFile: (p) => { if (shell.current().panel !== "files") shell.panel("files"); void project.openFile(p); },
    tools: true,
    mode: () => (localStorage.getItem(MODE) === "auto" ? "auto" : "ask"),
    setMode: (m: Mode) => localStorage.setItem(MODE, m),
    ensureChat: async () => {
      if (cur.id) return cur.id;
      const r = (await api.agent.request("POST", "/a/v1/chats", { folder: cur.folder })) as Open;
      cur.id = r.id; cur.folder = r.folder;
      return r.id as string;
    },
    titled: (title) => { cur.title = title; cur.named = true; void loadList(); },
    placeholder: (model) => (model ? `Message ${shortName(model)}` : modelComing() ? "Type now; it sends when the model is ready" : "Message"),
    empty,
    blocked: () => (cur.folder ? null : "Pick a folder to start"),
    gate: () => (cur.folder ? "" : `<div class="pick in">${picker()}</div>`),
    changed: () => { shell.chrome(); if (!convo.streaming) void loadList(); void project.refresh(); },
    branch: (turns) => { void api.agent.request("POST", "/a/v1/chats", { folder: cur.folder, turns }).then((r) => { show(r as Open); void loadList(); shell.toast("Branched into a new chat.", true); }); },
  });
  convo.turns = cur.turns;

  /** The recent folders (up to five) and "Choose another folder"; the chat's folder, once picked, is marked. */
  function picker(): string {
    const rows = recent.slice(0, 5).map((f) => `<button type="button" class="fold" data-pickf="${esc(f.path)}"${cur.folder?.path === f.path ? ' aria-current="true"' : ""} title="${esc(f.path)}">${ic("folder")}<b>${esc(f.name)}</b><span>${esc(home(f.path))}</span></button>`);
    // a folder picked from the dialog that is not among the five still shows, marked
    if (cur.folder && !recent.slice(0, 5).some((f) => f.path === cur.folder?.path)) {
      rows.unshift(`<button type="button" class="fold" data-pickf="${esc(cur.folder.path)}" aria-current="true" title="${esc(cur.folder.path)}">${ic("folder")}<b>${esc(cur.folder.name)}</b><span>${esc(home(cur.folder.path))}</span></button>`);
    }
    return `<div class="recent">${rows.join("")}<button type="button" class="fold other" data-pickf-other>${ic("plus")}<b>Choose another folder</b></button></div>`;
  }

  function empty(): string {
    const model = loadedModel();
    const coming = modelComing();
    const who = shortName(model || coming?.name || "") || "the model";
    let state = "";
    if (coming && !model) state = `<p class="note">${esc(coming.name || "The model")} is loading${coming.percent != null ? `, ${Math.round(coming.percent)}%` : ""}. Your first message goes as soon as it is ready.</p>`;
    else if (!model && S.server.state === "running") state = `<p class="note">The engine runs without a model. Pick one in Models.</p><div class="acts2"><button type="button" class="btn" data-go="models">Open Models</button></div>`;
    else if (!model && S.hasModel === false) state = `<p class="note">The server needs a model before it can start. Add one on the Models page.</p><div class="acts2"><button type="button" class="btn primary" data-go="models">Open Models</button></div>`;
    else if (!model) state = `<p class="note">The engine is not running. Start it here; you can type your first message while the model loads.</p><div class="acts2"><button type="button" class="btn primary" data-start>Start the engine</button></div>`;
    return `<div class="pick"><h2>What are we working on?</h2><p class="sub">Pick the folder ${esc(who)} works in. It reads and edits files only there.</p>${picker()}${state}</div>`;
  }

  /** The loaded model's short title for a chat saved before titles were written; the agent saves it and says so. */
  function name(c: Open): void {
    const ep = loadedModel();
    if (!c.id || !ep) return;
    c.named = true;
    void api.agent.request("POST", `/a/v1/chats/${c.id}/title`, { model: ep }, true).catch(() => undefined);
  }

  async function loadList(): Promise<void> {
    chats = ((await api.agent.request("GET", "/a/v1/chats")) as { chats: ChatSummary[] }).chats;
    shell.chrome();
  }

  async function loadRecent(): Promise<void> {
    recent = ((await api.agent.request("GET", "/a/v1/folders")) as { folders: ChatFolder[] }).folders;
    if (!cur.folder) { if (!convo.turns.length) convo.draw(); convo.chrome(); }
  }

  /** A folder for the chat, from a recent row or the system dialog: fixed once the first message is sent. */
  async function pickFolder(path: string | null): Promise<void> {
    if (cur.turns.length && cur.folder) return;
    const p = path ?? (await pick({ mode: "folder", side: "local", title: "Pick a folder to work in", yes: "Use this folder" }))?.path;
    if (p) await self.setFolder(p).catch((x) => shell.toast(errText(x)));
  }

  function show(o: Open): void {
    cur = o;
    if (!o.folder) void loadRecent().catch(() => undefined);
    convo.load(o.id ?? null, cur.turns, !!o.streaming);
    void project.show(cur.folder);
    shell.chrome();
    // a chat saved before titles were written gets one the first time it opens with a model loaded
    if (o.id && !o.named && loadedModel() && o.turns.some((t) => t.role === "assistant" && t.content)) name(o);
  }

  /** Before showing another chat: a reply still streaming stops (the agent keeps what it wrote). */
  async function leave(): Promise<void> {
    if (!convo.streaming) return;
    convo.stop();
    await convo.idle();
  }

  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const fold = t.closest<HTMLElement>("[data-pickf]");
    if (fold) { void pickFolder(fold.dataset.pickf as string).then(() => convo.focus()); return; }
    if (t.closest("[data-pickf-other]")) { void pickFolder(null).then(() => convo.focus()); return; }
    const goEl = t.closest<HTMLElement>("[data-go]");
    if (goEl) { shell.go(goEl.dataset.go as "models"); return; }
    const start = t.closest<HTMLButtonElement>("[data-start]");
    if (start) {
      start.disabled = true; start.innerHTML = `${hs("starting")}Starting`;
      void req("POST", "/m/v1/server/start").catch((x) => shell.toast(errText(x))).then(() => shell.refreshServer());
    }
  });

  const self: Chat = {
    view: {
      el,
      mount: () => convo.focus(),
      update(why) {
        if (why === "state" || why === "server" || why === "configured") { convo.chrome(); if (!convo.turns.length) convo.draw(); }
      },
    },
    convo,
    list: () => chats,
    cur: () => cur,
    title: () => (cur.turns.length ? (cur.named || cur.title ? cur.title || titleOf(cur.turns) : titleOf(cur.turns)) : ""),
    open(id) {
      if (id === cur.id) return;
      void leave().then(() => api.agent.request("GET", `/a/v1/chats/${id}`)).then((r) => show(r as Open), (x) => shell.toast(errText(x)));
    },
    fresh() {
      void leave().then(() => { show({ title: "", folder: null, turns: [] }); convo.focus(); });
    },
    async rename(id, title) {
      await api.agent.request("PATCH", `/a/v1/chats/${id}`, { title });
      if (id === cur.id) cur.title = title;
      await loadList();
      shell.chrome();
    },
    async remove(id) {
      await api.agent.request("DELETE", `/a/v1/chats/${id}`);
      if (id === cur.id) show({ title: "", folder: null, turns: [] });
      await loadList();
    },
    async setFolder(path) {
      const f = (await api.agent.request("POST", "/a/v1/folders", { path })) as ChatFolder;
      cur.folder = { id: f.id, name: f.name, path: f.path };
      if (cur.id) await api.agent.request("PATCH", `/a/v1/chats/${cur.id}`, { folder: { path: f.path } });
      if (!recent.some((x) => x.path === f.path)) recent.unshift(f);
      await project.show(cur.folder);
      convo.chrome(); if (!convo.turns.length) convo.draw();
      shell.chrome();
    },
    loadList,
  };
  return self;
}

/** A path with the user's home folder as "~" (/home/x, /Users/x or C:\\Users\\x). */
export function home(p: string): string {
  return p.replace(/^(\/home\/[^/]+|\/Users\/[^/]+|[A-Za-z]:\\Users\\[^\\]+)(?=$|[/\\])/, "~");
}

/** A model's name as the composer says it: "Qwen4" for "Qwen4 35B A3B" or "qwen4-35b-a3b". */
export function shortName(model: string): string {
  return model.split(/[\s_-]/)[0] || model;
}
