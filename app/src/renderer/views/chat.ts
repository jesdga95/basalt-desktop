// Chat: streamed markdown chat with the machine's loaded model. The conversations of this session are listed at the left.
import { Convo, loadedModel } from "../convo";
import { esc, html, ICON, num } from "../dom";
import type { Turn } from "../salty";
import { S } from "../store";
import { page, shell, type View } from "./view";

interface Chat { id: number; turns: Turn[] }
const chats: Chat[] = [];
let current = 0, nextId = 1;

const title = (c: Chat): string => (c.turns.find((t) => t.role === "user")?.content || "New chat").slice(0, 60);

export function chatView(): View {
  const el = page("chat", `<aside class="chats"><div class="hd"><span class="lbl">Chats</span><button type="button" data-new title="New chat">${ICON.plus}</button></div><div class="list"></div></aside>`
    + `<section class="conv"><div class="ch"></div><div class="body conv"></div></section>`);
  if (!chats.length) chats.push({ id: nextId++, turns: [] });
  if (!chats.some((c) => c.id === current)) current = chats[0].id;
  const list = el.querySelector(".list") as HTMLElement, head = el.querySelector(".ch") as HTMLElement;
  const convo = new Convo(el.querySelector(".body") as HTMLElement, {
    salty: false,
    placeholder: () => (loadedModel() ? `Message ${loadedModel()}` : "No model is loaded"),
    empty: () => {
      const model = loadedModel();
      if (model) return `<div class="empty"><h2>${esc(model)}</h2>Running on ${esc(S.machine?.name ?? "")}. Ask anything; replies stream as they are written.</div>`;
      return `<div class="empty"><h2>No model is loaded</h2>${S.server.state === "running" ? "The engine runs without a model. Load one from the model menu at the top." : "The engine is not running. Start it from the model menu at the top or the Engine page."}<button type="button" class="btn" data-engine>Open the Engine page</button></div>`;
    },
    changed: () => drawList(),
  });
  const chat = (): Chat => chats.find((c) => c.id === current) as Chat;
  convo.turns = chat().turns;
  convo.draw();

  function drawList(): void {
    html(list, chats.slice().reverse().map((c) => `<button type="button" class="it${c.id === current ? " on" : ""}" data-chat="${c.id}">${esc(title(c))}</button>`).join(""));
    const model = loadedModel();
    const ctx = num(S.frame?.engine?.max_context) ? (S.frame?.engine?.max_context as number) : 0;
    html(head, `<b>${esc(title(chat()))}</b><span class="dim mono" style="font-size:12px">${esc(S.machine?.name ?? "")}${model ? ` · ${esc(model)}` : ""}</span>`
      + `<span class="r">${ctx ? `context ${ctx >= 1000 ? `${Math.round(ctx / 1000)}K` : ctx}` : ""}</span>`);
  }
  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-engine]")) { shell.go("engine"); return; }
    if (t.closest("[data-new]") && !convo.streaming) {
      if (chat().turns.length) chats.push({ id: nextId++, turns: [] });
      current = chats[chats.length - 1].id;
      convo.turns = chat().turns; convo.draw(); convo.chrome(); drawList(); convo.focus();
      return;
    }
    const c = t.closest<HTMLElement>("[data-chat]");
    if (c && !convo.streaming) { current = Number(c.dataset.chat); convo.turns = chat().turns; convo.draw(); convo.chrome(); drawList(); }
  });
  drawList();
  return {
    el,
    mount: () => convo.focus(),
    update(why) {
      if (why === "state" || why === "server") { convo.chrome(); drawList(); if (!convo.turns.length) convo.draw(); }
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
