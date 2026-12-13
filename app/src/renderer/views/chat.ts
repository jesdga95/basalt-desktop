// The chat: one conversation at a time, kept on this computer by the agent. A chat may have a project folder (opened
// from the Files panel); then the model gets the folder's tools, and edits and commands go by the composer's mode.
// The chat is made once and kept, so the conversation stays as it was while pages come and go.
import type { ChatFolder, ChatSummary } from "../../shared/api";
import { Convo } from "../convo";
import { errText, esc } from "../dom";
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

/** Set once the first reply ever has been shown with its speed. */
const FIRST_REPLY = "basalt.firstReply";
const firstReply = (): boolean => !localStorage.getItem(FIRST_REPLY);
/** How edits and commands go, kept for every chat: Ask for edits until the user picks Auto. */
const MODE = "basalt.mode";
/** Prompts for the very first reply: long enough to show the speed, short to pick. */
const READY = [
  "Write a 600-word short story about a lighthouse keeper who finds a radio",
  "Explain how a GPU runs a transformer, step by step",
];

export interface Chat {
  view: View;
  convo: Convo;
  list(): ChatSummary[];
  cur(): Open;
  /** The title bar's words: the chat's title, empty for a new chat. */
  title(): string;
  open(id: string): void;
  fresh(): void;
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

  const convo = new Convo(el, {
    kind: () => (cur.folder ? "work" : "none"),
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
    placeholder: () => (loadedModel() ? `Message ${shortName(loadedModel())}` : modelComing() ? "Type now; it sends when the model is ready" : "Message"),
    empty,
    changed: () => { shell.chrome(); if (!convo.streaming) void loadList(); void project.refresh(); },
    speed: () => firstReply() && !cur.folder,
    spoke: () => localStorage.setItem(FIRST_REPLY, "1"),
    branch: (turns) => { void api.agent.request("POST", "/a/v1/chats", { folder: cur.folder, turns }).then((r) => { show(r as Open); void loadList(); shell.toast("Branched into a new chat.", true); }); },
    uncommitted: () => project.uncommitted(),
    review: () => shell.panel("changes"),
  });
  convo.turns = cur.turns;

  function empty(): string {
    const model = loadedModel();
    const where = `${esc(shortName(model))} on ${esc(S.machine?.name ?? "this PC")}`;
    if (model && firstReply() && !cur.folder) {
      return `<div class="hello"><h2>Ready. Pick something to watch it fly.</h2><p>${where} · or type your own below</p>`
        + `<div class="prompts">${READY.map((p) => `<button type="button" class="sq" data-prompt="${esc(p)}">${esc(p)}</button>`).join("")}</div></div>`;
    }
    if (model) return `<div class="hello"><h2>What are we working on?</h2><p>${cur.folder ? `${where} · in <code>${esc(cur.folder.name)}</code>` : `${where} · nothing leaves your network`}</p></div>`;
    const coming = modelComing();
    if (coming) return `<div class="hello"><h2>${esc(coming.name || "The model")} is loading${coming.percent != null ? `, ${Math.round(coming.percent)}%` : ""}</h2><p>Type your first message now; it goes as soon as the model is ready.</p></div>`;
    if (S.server.state === "running") return `<div class="hello"><h2>No model is loaded</h2><p>The engine runs without a model. Pick one in Models.</p><button type="button" class="btn" data-go="models">Open Models</button></div>`;
    return `<div class="hello"><h2>The engine is not running</h2><p>Start it here; you can type your first message while the model loads.</p><button type="button" class="btn primary" data-start>Start the engine</button></div>`;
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

  function show(o: Open): void {
    cur = o;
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
    const goEl = t.closest<HTMLElement>("[data-go]");
    if (goEl) { shell.go(goEl.dataset.go as "models"); return; }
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
      void req("POST", "/m/v1/server/start").catch((x) => shell.toast(errText(x))).then(() => shell.refreshServer());
    }
  });

  const self: Chat = {
    view: {
      el,
      mount: () => convo.focus(),
      update(why) {
        if (why === "state" || why === "server") { convo.chrome(); if (!convo.turns.length) convo.draw(); }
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
    async remove(id) {
      await api.agent.request("DELETE", `/a/v1/chats/${id}`);
      if (id === cur.id) show({ title: "", folder: null, turns: [] });
      await loadList();
    },
    async setFolder(path) {
      const f = (await api.agent.request("POST", "/a/v1/folders", { path })) as ChatFolder;
      cur.folder = { id: f.id, name: f.name, path: f.path };
      if (cur.id) await api.agent.request("PATCH", `/a/v1/chats/${cur.id}`, { folder: { path: f.path } });
      await project.show(cur.folder);
      convo.chrome(); if (!convo.turns.length) convo.draw();
      shell.chrome();
    },
    loadList,
  };
  return self;
}

/** A model's name as the composer says it: "Qwen4" for "Qwen4 35B A3B" or "qwen4-35b-a3b". */
export function shortName(model: string): string {
  return model.split(/[\s_-]/)[0] || model;
}
