// The one dialog of the app, for everything that would otherwise pop up inline. As a confirmation: deleting,
// forgetting, stopping the engine (the agent's approvals in Ask mode are cards docked above the composer, convo.ts). As a form: a chat's name, a branch's name, a server's address. A setting that is one number, one choice or one switch is not asked here: it is edited in its own row (inline.ts).
// A dim backdrop and a centred card: a title, one plain sentence, an optional preview (a diff or a command, in its own
// scroll) or the fields, then the secondary and the primary button. Escape is the secondary, Enter the primary; focus
// stays inside and goes back where it was. Several asks queue and show one at a time, "1 of 3" in the title row.
// A panel (the file picker, picker.ts) is a card of its own on the same backdrop, with the same queue and focus trap:
// Escape or a click on the backdrop closes it, and the panel answers through the function it is given.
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

/** One choice of a segmented field or a card of a cards field. */
export interface Option { value: string; label: string; /** said quietly under a choice while it is the one picked */ note?: string }

/** A form field: a text or number input (with quick values under it), a segmented choice of one, or cards to toggle
 * with All (at least one stays on; the value is "all" or the numbers, "0,1"). */
export interface Field {
  name: string; label: string; value?: string; placeholder?: string; mono?: boolean; type?: "text" | "number" | "choice" | "cards";
  suffix?: string; multiline?: boolean; options?: Option[]; quick?: Option[];
  /** Shown only while the values make this true (a gpu-mode choice while two cards or more are picked). */
  when?: (v: Record<string, string>) => boolean;
}

export interface Form extends Ask {
  fields: Field[];
  /** The values' problem in a sentence, or "" when they are fine; it shows as the values change, and the primary
   * waits while there is one. */
  check?: (v: Record<string, string>) => string;
  /** A panel beside the fields, filled again as the values change; a button in it with `data-set` (JSON of field
   * names to values) sets those fields. */
  live?: (v: Record<string, string>, box: HTMLElement) => void;
}

/** A card the caller builds: `build` fills it and calls `done` with the answer. */
export interface Panel {
  label: string;
  cls: string;
  key?: string;
  build(card: HTMLElement, done: (v: unknown) => void): void;
  /** Escape pressed: true when the panel took it (closed a menu of its own), else the panel closes. */
  escape?(): boolean;
}

type Answer = unknown;
interface Queued { ask: Ask | Form | Panel; done: (v: Answer) => void }
const queue: Queued[] = [];
type Shown = { q: Queued; el: HTMLElement; back: Element | null };
let shown: Shown | null = null;
/** Dialogs that a form asked over them (formOver) wait here, still on screen beneath it. */
const under: Shown[] = [];

/** Ask, and hear true for the primary, false for the secondary, or null when the ask was withdrawn. */
export function confirmDialog(ask: Ask): Promise<boolean | null> {
  return open(ask) as Promise<boolean | null>;
}

/** Ask for values: the fields' values for the primary, null for the secondary. */
export async function formDialog(form: Form): Promise<Record<string, string> | null> {
  const v = await open(form);
  return v && typeof v === "object" ? (v as Record<string, string>) : null;
}

/** A form asked from inside the dialog on screen (a panel): it shows over it at once, and the panel is back when it is answered. */
export async function formOver(form: Form): Promise<Record<string, string> | null> {
  const v = await new Promise<Answer>((done) => {
    if (shown) { under.push(shown); shown = null; }
    queue.unshift({ ask: form, done });
    next();
  });
  return v && typeof v === "object" ? (v as Record<string, string>) : null;
}

/** Show a panel: its answer, or null when it is closed. */
export async function panelDialog<T>(p: Panel): Promise<T | null> {
  const v = await open(p);
  return v === false || v === true || v == null ? null : (v as T);
}

function open(ask: Ask | Form | Panel): Promise<Answer> {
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
  if ("build" in a) {
    const card = document.createElement("div");
    card.className = a.cls;
    card.setAttribute("role", "dialog");
    card.setAttribute("aria-modal", "true");
    card.setAttribute("aria-label", a.label);
    el.appendChild(card);
    document.body.appendChild(el);
    shown = { q, el, back: document.activeElement };
    el.addEventListener("click", (e) => { if (e.target === el) close(false); });
    a.build(card, (v) => { if (shown?.q === q) close(v); });
    return;
  }
  const fields = "fields" in a ? a.fields.map(fieldHtml).join("") + `<p class="err dlg-err" hidden></p>` : "";
  const live = "live" in a && !!a.live;
  el.innerHTML = `<div class="dlg${live ? " live" : ""}" role="dialog" aria-modal="true" aria-labelledby="dlg-t"><div class="dlg-h"><b id="dlg-t">${esc(a.title)}</b><span class="dlg-n"></span></div>`
    + `<p>${esc(a.text)}</p>${a.preview ? `<div class="dlg-pre">${a.preview}</div>` : ""}`
    + (live ? `<div class="dlg-cols"><div>${fields}</div><div class="dlg-live" aria-live="polite"></div></div>` : fields)
    + `<div class="dlg-acts"><button type="button" class="btn" data-dno>${esc(a.no ?? "Cancel")}</button><button type="button" class="btn ${a.danger ? "danger" : "primary"}" data-dyes>${esc(a.yes)}</button></div></div>`;
  document.body.appendChild(el);
  shown = { q, el, back: document.activeElement };
  count();
  const first = el.querySelector<HTMLInputElement | HTMLTextAreaElement>("input:not([type=hidden]), textarea");
  if (first) { first.focus(); first.select(); } else (el.querySelector("[data-dyes]") as HTMLElement).focus({ focusVisible: false } as FocusOptions);
  const box = el.querySelector<HTMLElement>(".dlg-live");
  shows();
  if (box && "live" in a && a.live) a.live(values(), box);
  el.addEventListener("input", () => recheck());
  el.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const opt = t.closest<HTMLElement>("[data-opt], [role=switch]");
    if (opt) { pick(opt); recheck(); return; }
    const q = t.closest<HTMLElement>("[data-quick]");
    if (q) { const i = el.querySelector<HTMLInputElement>(`input[name="${CSS.escape(q.dataset.quick as string)}"]`); if (i) { i.value = q.dataset.v as string; i.focus(); } recheck(); return; }
    const sv = t.closest<HTMLElement>("[data-set]");
    if (sv) { for (const [k, v] of Object.entries(JSON.parse(sv.dataset.set as string) as Record<string, string>)) setField(el, k, v); recheck(); return; }
    if (t.closest("[data-dyes]")) yes();
    else if (t.closest("[data-dno]")) close(false);
  });
}

function fieldHtml(f: Field): string {
  return fieldBody(f).replace('class="dlg-f"', `class="dlg-f" data-field="${esc(f.name)}"`);
}

function fieldBody(f: Field): string {
  const label = `<span>${esc(f.label)}</span>`, hidden = `<input type="hidden" name="${esc(f.name)}" value="${esc(f.value ?? "")}">`;
  if (f.multiline) return `<label class="dlg-f">${label}<textarea name="${esc(f.name)}" rows="5" spellcheck="false">${esc(f.value ?? "")}</textarea></label>`;
  const mark = (on: boolean) => `<svg class="hx" width="9" height="10" viewBox="0 0 10 11" aria-hidden="true"><path d="M5 0.3l4.5 2.6v5.2L5 10.7 0.5 8.1V2.9z" fill="${on ? "#ff7a3d" : "none"}" stroke="${on ? "#ff7a3d" : "#5f6268"}" stroke-width="1"/></svg>`;
  const word = (value: string, text: string, on: boolean) => `<button type="button" class="word" data-opt="${esc(value)}" aria-pressed="${on}">${mark(on)}${esc(text)}</button>`;
  if (f.type === "choice") {
    const opts = f.options ?? [];
    // On and Off alone are a slide switch: the row is the button
    if (opts.length === 2 && opts[0].label === "On" && opts[1].label === "Off") {
      const on = (f.value ?? "") === opts[0].value;
      return `<div class="dlg-f" data-onoff="${esc(opts[0].value)},${esc(opts[1].value)}"><button type="button" class="tog" role="switch" aria-checked="${on}" aria-label="${esc(f.label)}"><span><b>${esc(f.label)}</b></span><i class="sw"></i></button>${hidden}</div>`;
    }
    return `<div class="dlg-f" role="group" aria-label="${esc(f.label)}">${label}<div class="words">${opts.map((o) => word(o.value, o.label, o.value === (f.value ?? ""))).join("")}</div>${notes(f)}${hidden}</div>`;
  }
  if (f.type === "cards") {
    // every card named reads as All too; the value stays as written until a card is pressed
    const on = new Set((f.value ?? "").split(",").map((x) => x.trim()).filter(Boolean));
    const all = f.value === "all" || !f.value || (f.options ?? []).every((o) => on.has(o.value));
    return `<div class="dlg-f" role="group" aria-label="${esc(f.label)}">${label}<div class="words multi">${word("all", "All", all)}`
      + `${(f.options ?? []).map((o) => word(o.value, o.label, all || on.has(o.value))).join("")}</div>${hidden}</div>`;
  }
  return `<label class="dlg-f">${label}<span class="fld wide"><input name="${esc(f.name)}" type="${f.type ?? "text"}"${f.mono ? ' class="mono"' : ""} value="${esc(f.value ?? "")}" placeholder="${esc(f.placeholder ?? "")}" spellcheck="false">${f.suffix ? `<span class="tag dim">${esc(f.suffix)}</span>` : ""}</span>`
    + `${f.quick?.length ? `<span class="quick">${f.quick.map((q) => `<button type="button" data-quick="${esc(f.name)}" data-v="${esc(q.value)}">${esc(q.label)}</button>`).join("")}</span>` : ""}</label>`;
}

/** The notes of a choice's options, each shown while its option is the picked one. */
function notes(f: Field): string {
  return (f.options ?? []).filter((o) => o.note).map((o) => `<span class="dlg-note" data-note="${esc(o.value)}"${o.value === (f.value ?? "") ? "" : " hidden"}>${esc(o.note as string)}</span>`).join("");
}

/** The hex marks follow the words' pressed state. */
function marks(seg: HTMLElement): void {
  seg.querySelectorAll<HTMLElement>("[data-opt]").forEach((b) => {
    const on = b.getAttribute("aria-pressed") === "true", p = b.querySelector("path");
    p?.setAttribute("fill", on ? "#ff7a3d" : "none");
    p?.setAttribute("stroke", on ? "#ff7a3d" : "#5f6268");
  });
}

/** A word or switch pressed: a choice of one moves to it; a card toggles (never the last one off), All turns every card on. */
function pick(b: HTMLElement): void {
  const sw = b.closest<HTMLElement>("[data-onoff]");
  if (sw && b.getAttribute("role") === "switch") {
    const [yes, no] = (sw.dataset.onoff as string).split(","), inp = sw.querySelector<HTMLInputElement>('input[type="hidden"]');
    if (!inp) return;
    inp.value = inp.value === yes ? no : yes;
    b.setAttribute("aria-checked", String(inp.value === yes));
    return;
  }
  const seg = b.closest(".words") as HTMLElement, input = seg.parentElement?.querySelector<HTMLInputElement>('input[type="hidden"]');
  if (!input) return;
  const btns = [...seg.querySelectorAll<HTMLElement>("[data-opt]")];
  if (!seg.classList.contains("multi")) {
    btns.forEach((x) => x.setAttribute("aria-pressed", String(x === b)));
    input.value = b.dataset.opt as string;
    seg.parentElement?.querySelectorAll<HTMLElement>("[data-note]").forEach((n) => { n.hidden = n.dataset.note !== input.value; });
    marks(seg);
    return;
  }
  const cards = btns.filter((x) => x.dataset.opt !== "all"), allBtn = btns.find((x) => x.dataset.opt === "all") as HTMLElement;
  if (b === allBtn) cards.forEach((x) => x.setAttribute("aria-pressed", "true"));
  else {
    const allOn = allBtn.getAttribute("aria-pressed") === "true";
    // from All, a card picks that card alone; otherwise it toggles, and the last one on stays on
    if (allOn) cards.forEach((x) => x.setAttribute("aria-pressed", String(x === b)));
    else if (!(b.getAttribute("aria-pressed") === "true" && cards.filter((x) => x.getAttribute("aria-pressed") === "true").length === 1)) b.setAttribute("aria-pressed", String(b.getAttribute("aria-pressed") !== "true"));
  }
  const on = cards.filter((x) => x.getAttribute("aria-pressed") === "true");
  const every = on.length === cards.length;
  allBtn.setAttribute("aria-pressed", String(every));
  input.value = every ? "all" : on.map((x) => x.dataset.opt).join(",");
  marks(seg);
}

/** A field set from outside its control: a choice or cards presses the matching segments, an input takes the value. */
function setField(root: HTMLElement, name: string, value: string): void {
  const input = root.querySelector<HTMLInputElement>(`[name="${CSS.escape(name)}"]`);
  if (!input) return;
  input.value = value;
  const swb = input.parentElement?.querySelector<HTMLElement>('[role="switch"]');
  if (swb) { swb.setAttribute("aria-checked", String(value === (input.parentElement?.dataset.onoff ?? "").split(",")[0])); return; }
  const seg = input.parentElement?.querySelector<HTMLElement>(".words");
  if (!seg) return;
  const on = new Set(value.split(","));
  const btns = [...seg.querySelectorAll<HTMLElement>("[data-opt]")];
  const every = seg.classList.contains("multi") && btns.filter((b) => b.dataset.opt !== "all").every((b) => on.has(b.dataset.opt as string));
  btns.forEach((b) => b.setAttribute("aria-pressed", String(every || on.has(b.dataset.opt as string))));
  marks(seg);
  input.parentElement?.querySelectorAll<HTMLElement>("[data-note]").forEach((n) => { n.hidden = n.dataset.note !== value; });
}

/** The fields with a `when` shown or hidden by the values. */
function shows(): void {
  if (!shown || !("fields" in shown.q.ask)) return;
  const v = values();
  for (const f of shown.q.ask.fields) {
    const box = f.when && shown.el.querySelector<HTMLElement>(`[data-field="${CSS.escape(f.name)}"]`);
    if (box && f.when) box.hidden = !f.when(v);
  }
}

function values(): Record<string, string> {
  const v: Record<string, string> = {};
  shown?.el.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>("[name]").forEach((i) => { v[i.name] = i.value.trim(); });
  return v;
}

/** The form's problem as the values change: said under the fields, and the primary waits. */
function recheck(): string {
  if (!shown || !("fields" in shown.q.ask)) return "";
  shows();
  const v = values();
  const problem = shown.q.ask.check?.(v) ?? "";
  const box = shown.el.querySelector<HTMLElement>(".dlg-live");
  if (box && shown.q.ask.live) shown.q.ask.live(v, box);
  const err = shown.el.querySelector(".dlg-err") as HTMLElement;
  err.textContent = problem; err.hidden = !problem;
  (shown.el.querySelector("[data-dyes]") as HTMLButtonElement).disabled = !!problem;
  return problem;
}

/** The primary: a confirmation is answered; a form's values are checked first. */
function yes(): void {
  if (!shown) return;
  const a = shown.q.ask;
  if ("build" in a) return;
  if (!("fields" in a)) { close(true); return; }
  if (recheck()) return;
  close(values());
}

function close(v: Answer): void {
  if (!shown) return;
  const { q, el, back } = shown;
  shown = null;
  el.remove();
  q.done(v);
  const prev = under.pop();
  if (prev) shown = prev;
  else if (queue.length) { next(); return; }
  if (back instanceof HTMLElement && back.isConnected) back.focus();
}

// keys while a dialog is up: Escape is the secondary, Enter the primary (or the focused button), Tab stays inside
function onKey(e: KeyboardEvent): void {
  if (!shown) return;
  const btns = [...shown.el.querySelectorAll<HTMLElement>("input, textarea, button")].filter((b) => !(b as HTMLButtonElement).disabled && b.offsetParent !== null);
  const panel = "build" in shown.q.ask;
  if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); const a = shown.q.ask; if (!("build" in a && a.escape?.())) close(false); }
  else if (panel && e.key !== "Tab" && !e.ctrlKey && !e.metaKey && shown.el.querySelector(":scope > .dlg")?.contains(e.target as Node)) return; // a panel in the dialog shell: its own controls take their keys
  else if (e.key === "Enter" && panel) e.stopImmediatePropagation();
  else if (e.key === "Enter" && !(e.shiftKey && (e.target as HTMLElement).matches("textarea"))) { e.preventDefault(); e.stopImmediatePropagation(); if (document.activeElement?.hasAttribute("data-dno")) close(false); else yes(); }
  else if (e.key === "Tab") {
    e.preventDefault();
    const i = btns.indexOf(document.activeElement as HTMLElement);
    btns[(i + (e.shiftKey ? btns.length - 1 : 1)) % btns.length].focus();
  } else if (!(e.target as HTMLElement).closest(".dlg input, .dlg textarea")) e.stopImmediatePropagation();
}
