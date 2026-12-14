// The app's popover menu: a trigger button and a list that opens above it, the same everywhere (the server menu, the
// composer's + menu). Rows are a check slot (for a list where one row is the current one), an icon, the label and an
// end mark such as a status hexagon. The menu is a `role="menu"`: arrows, Home and End move between the rows, Enter
// picks, Escape closes and gives the focus back to the trigger, Tab and a click outside close it.
import { esc, ic, type IconName } from "./dom";
import { stepIndex } from "./inline";

export interface PMItem {
  id: string;
  label: string;
  icon?: IconName;
  /** A row of a list with a current row: shows the check slot, filled when this row is the current one. */
  check?: boolean;
  /** Markup at the row's right end. */
  end?: string;
}
export type PMEntry = PMItem | { label: string } | { sep: true };

const isItem = (e: PMEntry): e is PMItem => "id" in e;

/** The menu's rows as markup. */
export function menuHtml(entries: PMEntry[]): string {
  return entries.map((e) => {
    if ("sep" in e) return `<div class="ps" role="separator"></div>`;
    if (!isItem(e)) return `<div class="pl" role="presentation">${esc(e.label)}</div>`;
    const lead = e.check === undefined ? "" : `<span class="sl">${e.check ? ic("check", "ck") : ""}</span>`;
    const role = e.check === undefined ? "menuitem" : "menuitemradio";
    return `<button type="button" class="pi" role="${role}"${e.check === undefined ? "" : ` aria-checked="${e.check}"`} tabindex="-1" data-pm="${esc(e.id)}">${lead}${e.icon ? ic(e.icon) : ""}<span class="pt">${esc(e.label)}</span>${e.end ? `<span class="pe">${e.end}</span>` : ""}</button>`;
  }).join("");
}

export interface PopMenuOpts {
  menu: HTMLElement;
  trigger: HTMLElement;
  /** The rows, asked each time the menu opens or is redrawn. */
  entries: () => PMEntry[];
  pick: (id: string) => void;
  /** What the menu is called, for screen readers. */
  label: string;
  /** Runs when the menu opens, after its rows are drawn. */
  opened?: () => void;
}

export class PopMenu {
  private on = false;
  constructor(private readonly o: PopMenuOpts) {
    const { menu, trigger } = o;
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", o.label);
    menu.hidden = true;
    trigger.setAttribute("aria-haspopup", "menu");
    trigger.setAttribute("aria-expanded", "false");
    trigger.addEventListener("click", () => (this.on ? this.hide(true) : this.show()));
    trigger.addEventListener("keydown", (e) => {
      if (this.on && e.key === "Escape") { e.preventDefault(); e.stopPropagation(); this.hide(true); }
      else if (!this.on && (e.key === "ArrowUp" || e.key === "ArrowDown")) { e.preventDefault(); this.show(); }
    });
    menu.addEventListener("click", (e) => {
      const it = (e.target as HTMLElement).closest<HTMLElement>("[data-pm]");
      if (!it) return;
      this.hide(true);
      o.pick(it.dataset.pm as string);
    });
    menu.addEventListener("keydown", (e) => {
      if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); this.hide(true); }
      else if (e.key === "Tab") this.hide(false);
      else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) {
        e.preventDefault();
        const list = this.items();
        list[stepIndex(list.indexOf(document.activeElement as HTMLButtonElement), list.length, e.key)]?.focus();
      }
    });
  }

  get isOpen(): boolean { return this.on; }

  private items(): HTMLButtonElement[] { return [...this.o.menu.querySelectorAll<HTMLButtonElement>(".pi")]; }

  private outside = (e: Event): void => {
    const t = e.target as Node;
    if (!this.o.menu.contains(t) && !this.o.trigger.contains(t)) this.hide(false);
  };

  show(): void {
    this.on = true;
    this.draw();
    this.o.menu.hidden = false;
    this.o.trigger.setAttribute("aria-expanded", "true");
    document.addEventListener("pointerdown", this.outside, true);
    // the keyboard lands on the current row, else the first
    (this.items().find((x) => x.getAttribute("aria-checked") === "true") ?? this.items()[0])?.focus();
    this.o.opened?.();
  }

  hide(back: boolean): void {
    if (!this.on) return;
    this.on = false;
    this.o.menu.hidden = true;
    this.o.trigger.setAttribute("aria-expanded", "false");
    document.removeEventListener("pointerdown", this.outside, true);
    if (back) this.o.trigger.focus();
  }

  /** Draw the rows again while the menu is open (a status changed), keeping the focused row. */
  redraw(): void {
    if (!this.on) return;
    const at = this.items().indexOf(document.activeElement as HTMLButtonElement);
    this.draw();
    if (at >= 0) this.items()[at]?.focus();
  }

  private draw(): void {
    const markup = menuHtml(this.o.entries());
    if (this.o.menu.innerHTML !== markup) this.o.menu.innerHTML = markup;
  }
}
