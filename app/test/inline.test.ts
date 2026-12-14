import { describe, expect, it } from "vitest";
import { NumberEdit, parseWhole, rangeWords, Setting, stepIndex } from "../src/renderer/inline";

const spec = { min: 0, max: 50 };

describe("a number typed in a row", () => {
  it("reads a whole number inside the range and says the range otherwise", () => {
    expect(parseWhole(" 12 ", spec)).toEqual({ ok: true, value: 12 });
    expect(parseWhole("1,000", { min: 0, max: 5000 })).toEqual({ ok: true, value: 1000 });
    for (const bad of ["", "-1", "51", "1.5", "ten", "1e3"]) expect(parseWhole(bad, spec)).toEqual({ ok: false, message: "From 0 to 50" });
    expect(rangeWords({ min: 0, max: 9, message: "A number of MiB, or 0" })).toBe("A number of MiB, or 0");
  });

  it("saves the value on commit, once, and keeps it", async () => {
    const saved: number[] = [];
    const e = new NumberEdit(3, spec, async (n) => { saved.push(n); });
    e.type("7");
    expect(await e.commit()).toBe(true);
    expect(await e.commit()).toBe(true);
    expect(saved).toEqual([7]);
    expect(e.setting.value).toBe(7);
  });

  it("keeps a wrong text in the field with its message, and saves nothing", async () => {
    const saved: number[] = [];
    const e = new NumberEdit(3, spec, async (n) => { saved.push(n); });
    e.type("99");
    expect(await e.commit()).toBe(false);
    expect(e.setting.error).toBe("From 0 to 50");
    expect(e.text).toBe("99");
    e.type("9");
    expect(e.setting.error).toBe("");
    expect(saved).toEqual([]);
  });

  it("puts the saved value back on Escape and clears the message", async () => {
    const e = new NumberEdit(3, spec, async () => {});
    e.type("99"); await e.commit();
    e.revert();
    expect(e.text).toBe("3");
    expect(e.setting.error).toBe("");
  });

  it("goes back to the saved value when the save fails, with the error under the row", async () => {
    const e = new NumberEdit(3, spec, async () => { throw new Error("Error invoking remote method 'x': Error: Port in use"); });
    e.type("8");
    expect(await e.commit()).toBe(false);
    expect(e.text).toBe("3");
    expect(e.setting.error).toBe("Port in use");
  });

  it("goes back quietly when the save says no because the caller already told the person", async () => {
    const e = new NumberEdit(3, spec, async () => false);
    e.type("8");
    expect(await e.commit()).toBe(false);
    expect(e.text).toBe("3");
    expect(e.setting.error).toBe("");
  });
});

describe("a saved setting", () => {
  it("is busy while the save runs and takes no second save meanwhile", async () => {
    let release = (): void => {};
    const seen: boolean[] = [];
    const s: Setting<boolean> = new Setting(false, () => new Promise<void>((r) => { release = r; }), () => seen.push(s.busy));
    const first = s.commit(true);
    expect(s.busy).toBe(true);
    expect(await s.commit(false)).toBe(false);
    release();
    expect(await first).toBe(true);
    expect(s.busy).toBe(false);
    expect(s.value).toBe(true);
    expect(seen).toEqual([true, false]);
  });

  it("does not save the value it already holds", async () => {
    let calls = 0;
    const s = new Setting("a", async () => { calls++; });
    await s.commit("a");
    expect(calls).toBe(0);
  });
});

describe("a menu's keys", () => {
  it("steps with the arrows, stops at the ends and jumps with Home and End", () => {
    expect(stepIndex(-1, 4, "ArrowDown")).toBe(0);
    expect(stepIndex(3, 4, "ArrowDown")).toBe(3);
    expect(stepIndex(0, 4, "ArrowUp")).toBe(0);
    expect(stepIndex(-1, 4, "ArrowUp")).toBe(3);
    expect(stepIndex(2, 4, "Home")).toBe(0);
    expect(stepIndex(0, 4, "End")).toBe(3);
    expect(stepIndex(0, 0, "ArrowDown")).toBe(-1);
  });
});

describe("a number's paint", () => {
  it("tells the row when a wrong text is refused, so the message shows", async () => {
    let n = 0;
    const e = new NumberEdit(3, spec, async () => {}, () => n++);
    e.type("99");
    await e.commit();
    expect(n).toBe(1);
  });
});
