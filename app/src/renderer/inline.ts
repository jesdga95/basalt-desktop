// Settings edited in their own row, the same everywhere: a number in a small field, a choice in a compact dropdown, on or
// off as the slide switch. A value is committed on Enter or when the field is left, Escape puts the saved one back, a
// wrong value is said in red under the row's hint, and while the save runs the row shows the busy hex. The rules of
// those are plain classes (Setting, parseWhole, stepIndex) so they are tested without a page; the row builders at the
// foot only wire them to the markup. A row is built once and kept: the view puts it into a slot of its markup (mount)
// and calls `update` with what the server says, which never overwrites a value being typed.
import { errText, esc, hexLoad } from "./dom";

/** The range of a whole number. `message` replaces the default "From a to b" when a setting words its own. */
export interface NumberSpec { min: number; max: number; message?: string }

/** "From 1024 to 65535". */
export const rangeWords = (s: NumberSpec): string => s.message ?? `From ${s.min} to ${s.max}`;

/** The text as a whole number inside the range, or the short line that says what is wrong. */
export function parseWhole(raw: string, spec: NumberSpec): { ok: true; value: number } | { ok: false; message: string } {
  const t = raw.trim().replace(/[,_ ]/g, "");
  const n = Number(t);
  return t !== "" && /^-?\d+$/.test(t) && Number.isSafeInteger(n) && n >= spec.min && n <= spec.max ? { ok: true, value: n } : { ok: false, message: rangeWords(spec) };
}

/** What a save says: nothing or true when it took, false when the caller already told the person why it did not, or it
 * throws and the error text goes under the row's hint. */
export type Save<T> = (value: T) => Promise<boolean | void>;

/** One saved setting: the value the server holds, a save in flight and the last error. `changed` runs on every change
 * of state so a row can paint it. A value is saved only when it differs, and never while another save runs. */
export class Setting<T> {
  error = "";
  busy = false;
  constructor(public value: T, private readonly save: Save<T>, private readonly changed: () => void = () => {}) {}

  /** Save `next`; true when the setting now holds it. */
  async commit(next: T): Promise<boolean> {
    if (this.busy) return false;
    if (next === this.value) { this.error = ""; this.changed(); return true; }
    this.busy = true; this.error = ""; this.changed();
    let ok = false;
    try { ok = (await this.save(next)) !== false; } catch (e) { this.error = errText(e); }
    if (ok) this.value = next;
    this.busy = false; this.changed();
    return ok;
  }

  /** The server's value, from outside. */
  set(value: T): void { this.value = value; this.changed(); }
}

/** A number being typed: `text` is the field, `setting` the saved value. Enter or leaving the field calls `commit`; a
 * wrong text stays in the field with its message, a right one is saved; Escape calls `revert`. */
export class NumberEdit {
  text: string;
  readonly setting: Setting<number>;
  constructor(value: number, private readonly spec: NumberSpec, save: Save<number>, private readonly changed: () => void = () => {}) {
    this.text = String(value);
    this.setting = new Setting(value, save, changed);
  }

  /** Typing never saves; it only clears the old message. */
  type(text: string): void { this.text = text; if (this.setting.error) this.setting.error = ""; }

  async commit(): Promise<boolean> {
    const p = parseWhole(this.text, this.spec);
    if (!p.ok) { this.setting.error = p.message; this.changed(); return false; }
    const ok = await this.setting.commit(p.value);
    this.text = String(this.setting.value);
    return ok;
  }

  /** Escape: the saved value back, no message. */
  revert(): void { this.text = String(this.setting.value); this.setting.error = ""; }
}

/** The index a key moves a menu's focus to: arrows step (and stop at the ends), Home and End jump. -1 is nothing focused yet. */
export function stepIndex(i: number, n: number, key: string): number {
  if (!n) return -1;
  if (key === "Home") return 0;
  if (key === "End") return n - 1;
  if (key === "ArrowDown") return Math.min(n - 1, i + 1);
  if (key === "ArrowUp") return i < 0 ? n - 1 : Math.max(0, i - 1);
  return i;
}

/** A row on a page: its element, and `update` with the server's value (and a new hint) after the page loaded again. */
export interface InlineRow<T> { el: HTMLElement; update(value: T, hint?: string): void }

let ids = 0;
const CHEV = '<svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true"><path d="M3 4.5l3 3 3-3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>';
const CHECK = '<svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><path d="M3 7.2l2.6 2.6L11 4.4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>';

/** The markup placeholder a row goes into: `<div data-slot="port"></div>`. */
export const slot = (key: string): string => `<div data-slot="${esc(key)}"></div>`;

/** Put a row into its slot of `root` (when the markup was drawn again) and update it. */
export function mount<T>(root: ParentNode, key: string, row: InlineRow<T>, value: T, hint?: string): void {
  const at = root.querySelector(`[data-slot="${CSS.escape(key)}"]`);
  if (at) at.replaceWith(row.el);
  row.update(value, hint);
}

function frame(title: string, hint: string, kind: string): { el: HTMLElement; id: string; hint: HTMLElement; err: HTMLElement; side: HTMLElement } {
  const id = `inl-${++ids}`;
  const el = document.createElement("div");
  el.className = "mrow two inl";
  el.dataset.inline = kind;
  el.innerHTML = `<div><b id="${id}-t">${esc(title)}</b><span class="inl-hint" id="${id}-h">${esc(hint)}</span><span class="inl-err" id="${id}-e" role="alert" hidden></span></div><div class="inl-side"></div>`;
  return { el, id, hint: el.querySelector(".inl-hint") as HTMLElement, err: el.querySelector(".inl-err") as HTMLElement, side: el.querySelector(".inl-side") as HTMLElement };
}

const busyMark = (on: boolean): string => (on ? `<span class="inl-busy">${hexLoad(13, "Saving")}</span>` : "");

export interface NumberOpts {
  title: string; hint: string; value: number; spec: NumberSpec; save: Save<number>;
  /** The field's width in px (64 by default; 72 for a port or a longer figure). */
  width?: number; attr?: string;
}

/** A number in a small right-aligned field. */
export function numberRow(o: NumberOpts): InlineRow<number> {
  const f = frame(o.title, o.hint, "number");
  const edit: NumberEdit = new NumberEdit(o.value, o.spec, o.save, paint);
  f.side.innerHTML = `<span class="inl-busy-slot"></span><span class="fld num" style="width:${o.width ?? 64}px"><input type="text" inputmode="numeric" spellcheck="false" autocomplete="off" aria-labelledby="${f.id}-t" aria-describedby="${f.id}-h ${f.id}-e"${o.attr ? ` ${o.attr}` : ""}></span>`;
  const input = f.side.querySelector("input") as HTMLInputElement;
  const slotEl = f.side.querySelector(".inl-busy-slot") as HTMLElement;
  input.value = edit.text;
  function paint(): void {
    const s = edit.setting;
    if (document.activeElement !== input || s.busy || s.error) input.value = edit.text;
    input.disabled = s.busy;
    input.setAttribute("aria-invalid", String(!!s.error));
    input.setAttribute("aria-busy", String(s.busy));
    f.err.textContent = s.error; f.err.hidden = !s.error;
    f.el.classList.toggle("bad", !!s.error);
    slotEl.innerHTML = busyMark(s.busy);
  }
  /** Commit; a field that was busy gets the focus back, so typing goes on where it was. */
  const commit = async (): Promise<void> => {
    edit.type(input.value);
    const had = document.activeElement === input;
    await edit.commit();
    input.value = edit.text;
    if (had && !input.disabled) input.focus();
  };
  input.addEventListener("input", () => { edit.type(input.value); paint(); });
  input.addEventListener("change", () => void commit());
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") { e.preventDefault(); void commit(); }
    else if (e.key === "Escape") { edit.revert(); paint(); input.select(); e.stopPropagation(); }
  });
  paint();
  return {
    el: f.el,
    update(value, hint) {
      if (hint != null) f.hint.textContent = hint;
      if (document.activeElement === input || edit.setting.busy) return;
      edit.text = String(value);
      edit.setting.set(value);
    },
  };
}

export interface ChoiceOpt { value: string; label: string; hint?: string }
export interface ChoiceOpts { title: string; hint: string; options: ChoiceOpt[]; value: string; save: Save<string>; width?: number; attr?: string }

/** A choice in a compact dropdown: the menu is the app's popover with the check on the chosen item. */
export function choiceRow(o: ChoiceOpts): InlineRow<string> {
  const f = frame(o.title, o.hint, "choice");
  const set = new Setting(o.value, o.save, paint);
  let open = false;
  f.side.innerHTML = `<span class="inl-busy-slot"></span><div class="ms-sel dd" style="width:${o.width ?? 96}px"><button class="ms-fld" type="button" aria-haspopup="listbox" aria-expanded="false" aria-labelledby="${f.id}-t ${f.id}-b" aria-describedby="${f.id}-h ${f.id}-e" id="${f.id}-b"${o.attr ? ` ${o.attr}` : ""}><b></b>${CHEV}</button><div class="ms-menu" role="listbox" aria-labelledby="${f.id}-t" hidden></div></div>`;
  const btn = f.side.querySelector(".ms-fld") as HTMLButtonElement, menu = f.side.querySelector(".ms-menu") as HTMLElement;
  const sel = f.side.querySelector(".ms-sel") as HTMLElement, slotEl = f.side.querySelector(".inl-busy-slot") as HTMLElement;
  const word = (v: string): string => o.options.find((x) => x.value === v)?.label ?? v;
  const items = (): HTMLButtonElement[] => [...menu.querySelectorAll<HTMLButtonElement>(".ms-mi")];

  function paint(): void {
    (btn.querySelector("b") as HTMLElement).textContent = word(set.value);
    btn.disabled = set.busy;
    f.err.textContent = set.error; f.err.hidden = !set.error;
    f.el.classList.toggle("bad", !!set.error);
    slotEl.innerHTML = busyMark(set.busy);
    menu.innerHTML = o.options.map((x) => {
      const on = x.value === set.value;
      return `<button class="ms-mi" type="button" role="option" tabindex="-1" aria-selected="${on}" data-v="${esc(x.value)}"><span>${on ? CHECK : ""}</span><span><b>${esc(x.label)}</b>${x.hint ? `<small>${esc(x.hint)}</small>` : ""}</span></button>`;
    }).join("");
  }
  function close(back: boolean): void {
    if (!open) return;
    open = false; menu.hidden = true; btn.setAttribute("aria-expanded", "false"); sel.classList.remove("up");
    document.removeEventListener("pointerdown", outside, true);
    if (back) btn.focus();
  }
  function outside(e: Event): void { if (!sel.contains(e.target as Node)) close(false); }
  function show(): void {
    open = true; menu.hidden = false; btn.setAttribute("aria-expanded", "true");
    // below the field unless the window has no room there and has more above
    const r = btn.getBoundingClientRect(), h = menu.offsetHeight;
    sel.classList.toggle("up", r.bottom + h + 12 > innerHeight && r.top > innerHeight - r.bottom);
    document.addEventListener("pointerdown", outside, true);
    (items().find((x) => x.getAttribute("aria-selected") === "true") ?? items()[0])?.focus();
  }
  btn.addEventListener("click", () => (open ? close(true) : show()));
  btn.addEventListener("keydown", (e) => { if (!open && (e.key === "ArrowDown" || e.key === "ArrowUp")) { e.preventDefault(); show(); } });
  menu.addEventListener("click", (e) => {
    const it = (e.target as HTMLElement).closest<HTMLElement>(".ms-mi");
    if (!it) return;
    close(true);
    void set.commit(it.dataset.v as string);
  });
  sel.addEventListener("keydown", (e) => {
    if (!open) return;
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(true); }
    else if (e.key === "Tab") close(false);
    else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) {
      e.preventDefault();
      const list = items();
      list[stepIndex(list.indexOf(document.activeElement as HTMLButtonElement), list.length, e.key)]?.focus();
    }
  });
  paint();
  return {
    el: f.el,
    update(value, hint) {
      if (hint != null) f.hint.textContent = hint;
      if (set.busy) return;
      set.set(value);
    },
  };
}

export interface SwitchOpts { title: string; hint: string; on: boolean; save: Save<boolean>; attr?: string }

/** On or off as the slide switch: the whole row is the button. While the save runs the row is busy. */
export function switchRow(o: SwitchOpts): InlineRow<boolean> {
  const set = new Setting(o.on, o.save, paint);
  const id = `inl-${++ids}`;
  const el = document.createElement("button");
  el.type = "button";
  el.className = "mrow two tog inl";
  el.dataset.inline = "switch";
  el.setAttribute("role", "switch");
  el.innerHTML = `<div><b id="${id}-t">${esc(o.title)}</b><span class="inl-hint">${esc(o.hint)}</span><span class="inl-err" role="alert" hidden></span></div><span class="inl-side"><span class="inl-busy-slot"></span><i class="sw"></i></span>`;
  if (o.attr) for (const m of o.attr.matchAll(/([\w-]+)="([^"]*)"/g)) el.setAttribute(m[1], m[2]);
  const hint = el.querySelector(".inl-hint") as HTMLElement, err = el.querySelector(".inl-err") as HTMLElement, slotEl = el.querySelector(".inl-busy-slot") as HTMLElement;
  function paint(): void {
    el.setAttribute("aria-checked", String(set.value));
    el.setAttribute("aria-busy", String(set.busy));
    el.disabled = set.busy;
    err.textContent = set.error; err.hidden = !set.error;
    slotEl.innerHTML = busyMark(set.busy);
  }
  el.addEventListener("click", () => void set.commit(!set.value));
  paint();
  return { el, update(value, h) { if (h != null) hint.textContent = h; if (!set.busy) set.set(value); } };
}
