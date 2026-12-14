import { describe, expect, it } from "vitest";
import { menuHtml } from "../src/renderer/popmenu";

describe("popover menu rows", () => {
  const html = menuHtml([{ label: "Servers" }, { id: "m:a", label: "box", icon: "server", check: true, end: "<i></i>" }, { id: "m:b", label: "pc", check: false }, { sep: true }, { id: "add", label: "Add <server>", icon: "plus" }]);
  it("draws a list with a current row as radio items, the current one checked", () => {
    expect(html).toContain('role="menuitemradio" aria-checked="true" tabindex="-1" data-pm="m:a"');
    expect(html).toContain('role="menuitemradio" aria-checked="false" tabindex="-1" data-pm="m:b"');
  });
  it("draws a plain action as a menu item with no check slot, and escapes the label", () => {
    const add = html.slice(html.indexOf('data-pm="add"') - 80);
    expect(add).toContain('role="menuitem" tabindex="-1" data-pm="add"');
    expect(add).not.toContain('class="sl"');
    expect(html).toContain("Add &lt;server&gt;");
  });
  it("keeps labels and separators out of the focus order", () => {
    expect(html).toContain('<div class="pl" role="presentation">Servers</div>');
    expect(html).toContain('role="separator"');
  });
});
