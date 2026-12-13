// The chat switcher (Ctrl+K): type to search every chat's title and messages, arrows to move, Enter to open, Escape
// to close. New chat is the first row.
import type { ChatHit } from "../../shared/api";
import { esc, html } from "../dom";
import { api } from "../store";
import { shell } from "./view";

let box: HTMLElement | null = null;

export function openSwitcher(): void {
  if (box) { (box.querySelector("input") as HTMLInputElement).select(); return; }
  box = document.createElement("div");
  box.className = "ksw";
  box.innerHTML = `<div class="kp pp"><input placeholder="Search chats" spellcheck="false"><div class="kl"></div><div class="kh"><span><kbd>↑</kbd><kbd>↓</kbd> move</span><span><kbd>Enter</kbd> open</span><span><kbd>Esc</kbd> close</span></div></div>`;
  document.body.appendChild(box);
  const input = box.querySelector("input") as HTMLInputElement, list = box.querySelector(".kl") as HTMLElement;
  let hits: ChatHit[] = [], at = 0, asked = 0;
  const rows = () => [{ id: "", title: "New chat", snippet: "" } as ChatHit, ...hits];
  const draw = () => html(list, rows().map((h, i) => `<button type="button" class="kr${i === at ? " on" : ""}" data-k="${i}"><span class="kt">${esc(h.title)}</span>${h.snippet ? `<span class="ks">${esc(h.snippet)}</span>` : ""}${h.folder ? `<span class="kf">${esc(h.folder.name)}</span>` : ""}</button>`).join(""));
  const search = async () => {
    const n = ++asked;
    const r = await (api.agent.request("GET", `/a/v1/chats?q=${encodeURIComponent(input.value)}`) as Promise<{ chats: ChatHit[] }>).then((x) => x.chats, () => []);
    if (n !== asked) return; // a newer search is on its way
    hits = r; at = input.value.trim() && hits.length ? 1 : 0; draw();
  };
  const open = (i: number) => {
    const h = rows()[i];
    close();
    shell.go("chat", h?.id ? { open: h.id } : { fresh: true });
  };
  input.addEventListener("input", () => void search());
  box.addEventListener("keydown", (e) => {
    const n = rows().length;
    if (e.key === "ArrowDown") { at = (at + 1) % n; draw(); e.preventDefault(); }
    else if (e.key === "ArrowUp") { at = (at - 1 + n) % n; draw(); e.preventDefault(); }
    else if (e.key === "Enter") { open(at); e.preventDefault(); }
    else if (e.key === "Escape") { close(); e.preventDefault(); e.stopPropagation(); }
  });
  box.addEventListener("mousedown", (e) => {
    const r = (e.target as HTMLElement).closest<HTMLElement>("[data-k]");
    if (r) { open(Number(r.dataset.k)); return; }
    if (!(e.target as HTMLElement).closest(".kp")) close();
  });
  draw();
  input.focus();
  void search();
}

function close(): void {
  box?.remove();
  box = null;
}
