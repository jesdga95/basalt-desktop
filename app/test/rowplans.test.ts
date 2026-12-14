import { describe, expect, it } from "vitest";
import { Latest, RowPlans } from "../src/renderer/rowplans";

const tick = () => new Promise((r) => setTimeout(r, 0));

describe("a dialog's plans", () => {
  it("draw only the newest draft's answer", async () => {
    const asks = new Latest(), drawn: string[] = [];
    const ask = (name: string, ms: number) => {
      const a = asks.next();
      return new Promise<void>((done) => setTimeout(() => { if (a.current()) drawn.push(name); done(); }, ms));
    };
    // the first draft's plan lands last of all, the second's while the third runs: neither is drawn
    const one = ask("first draft", 30), two = ask("second draft", 5), three = ask("third draft", 15);
    await Promise.all([one, two, three]);
    expect(drawn).toEqual(["third draft"]);
  });
  it("abort the ask a newer draft replaces, and every ask once the dialog closes", () => {
    const asks = new Latest();
    const a = asks.next(), b = asks.next();
    expect(a.signal.aborted).toBe(true);
    expect(b.current()).toBe(true);
    asks.stop();
    expect(b.signal.aborted).toBe(true);
    expect(b.current()).toBe(false);
  });
});

describe("the list's plans", () => {
  const list = (ids: string[], onScreen: string[]) => {
    const asked: string[] = [], answered: [string, string][] = [];
    let finished = 0;
    const waiting = new Map<string, () => void>();
    const rows = new RowPlans<string>({
      order: () => ids,
      visible: () => new Set(onScreen),
      plan: (id, signal) => new Promise((done, fail) => {
        asked.push(id);
        waiting.set(id, () => done(`plan of ${id}`));
        signal.addEventListener("abort", () => fail(new Error("aborted")));
      }),
      answer: (id, a) => answered.push([id, a]),
      finished: () => { finished++; },
    });
    const land = async (id: string) => { waiting.get(id)?.(); await tick(); };
    return { rows, asked, answered, land, finished: () => finished, onScreen };
  };

  it("run one at a time, the rows on screen first, each answer to its own row", async () => {
    const l = list(["a", "b", "c", "d"], ["c", "d"]);
    const pass = l.rows.run();
    await tick();
    expect(l.asked).toEqual(["c"]);
    void l.rows.run(); // a second call joins the pass
    await tick();
    expect(l.asked).toEqual(["c"]);
    await l.land("c");
    expect(l.answered).toEqual([["c", "plan of c"]]);
    // scrolled meanwhile: the rows now on screen come next
    l.onScreen.splice(0, 2, "a");
    await l.land("d");
    expect(l.asked).toEqual(["c", "d", "a"]);
    await l.land("a");
    await l.land("b");
    await pass;
    expect(l.answered.map(([id]) => id)).toEqual(["c", "d", "a", "b"]);
    expect(l.answered.every(([id, a]) => a === `plan of ${id}`)).toBe(true);
    expect(l.finished()).toBe(1);
  });

  it("stop with the page and plan a row again once it is forgotten", async () => {
    const l = list(["a", "b"], []);
    const pass = l.rows.run();
    await tick();
    l.rows.stop();
    await pass;
    expect(l.answered).toEqual([]);
    expect(l.finished()).toBe(0);
    const again = l.rows.run();
    await tick();
    await l.land("a");
    await l.land("b");
    await again;
    l.rows.forget("a");
    const third = l.rows.run();
    await tick();
    await l.land("a");
    await third;
    expect(l.answered.map(([id]) => id)).toEqual(["a", "b", "a"]);
  });
});
