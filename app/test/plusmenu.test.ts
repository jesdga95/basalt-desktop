import { describe, expect, it } from "vitest";
import { plusEntries } from "../src/renderer/plusmenu";

const ids = (l: ReturnType<typeof plusEntries>) => l.map((e) => ("id" in e ? e.id : "sep" in e ? "-" : e.label));

describe("the composer's + menu", () => {
  it("lists the models with a check on the chat's one when the server has several", () => {
    const l = plusEntries([{ id: "a", status: { value: "loaded" } }, { id: "b" }, { id: "c", status: { value: "loading" } }], "b");
    expect(ids(l)).toEqual(["Model", "model:a", "model:b", "model:c", "-", "attach", "agent"]);
    expect(l.filter((e) => "check" in e && e.check).map((e) => (e as { id: string }).id)).toEqual(["model:b"]);
    expect(JSON.stringify(l)).toContain("hs ready");
    expect(JSON.stringify(l)).toContain("hs starting");
    expect(JSON.stringify(l)).toContain("hs idle");
    expect(JSON.stringify(plusEntries([{ id: "a", status: { value: "failed" } }, { id: "b", status: { value: "unloaded" } }], "a"))).toContain("hs offline");
  });
  it("leaves the Model section out for one model or none", () => {
    expect(ids(plusEntries([{ id: "a" }], "a"))).toEqual(["attach", "agent"]);
    expect(ids(plusEntries([], ""))).toEqual(["attach", "agent"]);
  });
});
