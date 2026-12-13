// The one dialog of the app, for everything that would otherwise pop up inline. As a confirmation: deleting,
// forgetting, stopping the engine (the agent's approvals in Ask mode are cards docked above the composer, convo.ts). As a form: a setting's new value, a folder path, a chat's name.
// A dim backdrop and a centred card: a title, one plain sentence, an optional preview (a diff or a command, in its own
// scroll) or the fields, then the secondary and the primary button. Escape is the secondary, Enter the primary; focus
// stays inside and goes back where it was. Several asks queue and show one at a time, "1 of 3" in the title row.
import { esc } from "./dom";

export interface Ask {
  title: string;
  text: string;
  /** Markup for the preview block: a diff's rows or a command line. */
  preview?: string;
  yes: string;
  no?: string;
  /** The primary destroys something: red, not orange. */
  danger?: boolean;
  /** Names the ask so it is not queued twice and can be withdrawn (see drop). */
  key?: string;
}

export interface Field { name: string; label: string; value?: string; placeholder?: string; mono?: boolean; type?: "text" | "number"; suffix?: string; multiline?: boolean }

export interface Form extends Ask {
  fields: Field[];
  /** The values' problem in a sentence, or "" when they are fine; the dialog stays open on a problem. */
  check?: (v: Record<string, string>) => string;
}

type Answer = boolean | null | Record<string, string>;
interface Queued { ask: Ask | Form; done: (v: Answer) => void }
const queue: Queued[] = [];
let shown: { q: Queued; el: HTMLElement; back: Element | null } | null = null;

/** Ask, and hear true for the primary, false for the secondary, or null when the ask was withdrawn. */
export function confirmDialog(ask: Ask): Promise<boolean | null> {
  return open(ask) as Promise<boolean | null>;
}

/** Ask for values: the fields' values for the primary, null for the secondary. */
export async function formDialog(form: Form): Promise<Record<string, string> | null> {
  const v = await open(form);
  return v && typeof v === "object" ? v : null;
}

function open(ask: Ask | Form): Promise<Answer> {
  if (ask.key && (shown?.q.ask.key === ask.key || queue.some((q) => q.ask.key === ask.key))) return Promise.resolve(null);
  return new Promise((done) => { queue.push({ ask, done }); if (!shown) next(); else count(); });
}

/** Withdraw an ask that no longer stands (decided elsewhere, or its reply stopped). */
export function drop(key: string): void {
  const i = queue.findIndex((q) => q.ask.key === key);
  if (i >= 0) queue.splice(i, 1)[0].done(null);
  if (shown?.q.ask.key === key) close(null);
  else count();
}

/** The keys of the asks still standing. */
export function asking(): string[] {
  return [...(shown?.q.ask.key ? [shown.q.ask.key] : []), ...queue.map((q) => q.ask.key).filter((k): k is string => !!k)];
}

function count(): void {
  const n = shown?.el.querySelector(".dlg-n");
  if (n) n.textContent = queue.length ? `1 of ${queue.length + 1}` : "";
}

let listening = false;
function next(): void {
  const q = queue.shift();
  if (!q) return;
  if (!listening) { document.addEventListener("keydown", onKey, true); listening = true; }
  const a = q.ask;
  const el = document.createElement("div");
  el.className = "dlg-back";
  el.innerHTML = `<div class="dlg" role="dialog" aria-modal="true" aria-labelledby="dlg-t"><div class="dlg-h"><b id="dlg-t">${esc(a.title)}</b><span class="dlg-n"></span></div>`
    + `<p>${esc(a.text)}</p>${a.preview ? `<div class="dlg-pre">${a.preview}</div>` : ""}`
    + ("fields" in a ? a.fields.map((f) => f.multiline
      ? `<label class="dlg-f"><span>${esc(f.label)}</span><textarea name="${esc(f.name)}" rows="5" spellcheck="false">${esc(f.value ?? "")}</textarea></label>`
      : `<label class="dlg-f"><span>${esc(f.label)}</span><span class="fld wide"><input name="${esc(f.name)}" type="${f.type ?? "text"}"${f.mono ? ' class="mono"' : ""} value="${esc(f.value ?? "")}" placeholder="${esc(f.placeholder ?? "")}" spellcheck="false">${f.suffix ? `<span class="tag dim">${esc(f.suffix)}</span>` : ""}</span></label>`).join("") + `<p class="err dlg-err" hidden></p>` : "")
    + `<div class="dlg-acts"><button type="button" class="btn" data-dno>${esc(a.no ?? "Cancel")}</button><button type="button" class="btn ${a.danger ? "danger" : "primary"}" data-dyes>${esc(a.yes)}</button></div></div>`;
  document.body.appendChild(el);
  shown = { q, el, back: document.activeElement };
  count();
  const first = el.querySelector<HTMLInputElement | HTMLTextAreaElement>("input, textarea");
  if (first) { first.focus(); first.select(); } else (el.querySelector("[data-dyes]") as HTMLElement).focus({ focusVisible: false } as FocusOptions);
  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("[data-dyes]")) yes();
    else if (t.closest("[data-dno]")) close(false);
  });
}

/** The primary: a confirmation is answered; a form's values are checked first. */
function yes(): void {
  if (!shown) return;
  const a = shown.q.ask;
  if (!("fields" in a)) { close(true); return; }
  const v: Record<string, string> = {};
  shown.el.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>("[name]").forEach((i) => { v[i.name] = i.value.trim(); });
  const problem = a.check?.(v) ?? "";
  const err = shown.el.querySelector(".dlg-err") as HTMLElement;
  if (problem) { err.textContent = problem; err.hidden = false; return; }
  close(v);
}

function close(v: Answer): void {
  if (!shown) return;
  const { q, el, back } = shown;
  shown = null;
  el.remove();
  q.done(v);
  if (queue.length) next();
  else if (back instanceof HTMLElement && back.isConnected) back.focus();
}

// keys while a dialog is up: Escape is the secondary, Enter the primary (or the focused button), Tab stays inside
function onKey(e: KeyboardEvent): void {
  if (!shown) return;
  const btns = [...shown.el.querySelectorAll<HTMLElement>("input, textarea, button")];
  if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); close(false); }
  else if (e.key === "Enter" && !(e.shiftKey && (e.target as HTMLElement).matches("textarea"))) { e.preventDefault(); e.stopImmediatePropagation(); if (document.activeElement?.hasAttribute("data-dno")) close(false); else yes(); }
  else if (e.key === "Tab") {
    e.preventDefault();
    const i = btns.indexOf(document.activeElement as HTMLElement);
    btns[(i + (e.shiftKey ? btns.length - 1 : 1)) % btns.length].focus();
  } else if (!(e.target as HTMLElement).closest(".dlg input, .dlg textarea")) e.stopImmediatePropagation();
}
