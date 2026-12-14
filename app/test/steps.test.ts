// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from "vitest";
import { PLAN, FIRST_STEPS, STEP } from "../src/shared/steps";
import { steps } from "../src/renderer/steps";

let root: HTMLElement;
beforeEach(() => { document.body.innerHTML = `<input id="host"><ol id="s"></ol>`; root = document.getElementById("s")!; });
const states = (): string[] => [...root.querySelectorAll<HTMLElement>(".step")].map((li) => `${li.dataset.step}:${li.dataset.state}`);

describe("the SSH install's step list", () => {
  it("shows the first steps pending, then the whole plan once the system is known", () => {
    const s = steps(root, FIRST_STEPS);
    expect(states()).toEqual([`${STEP.detect}:pending`, `${STEP.find}:pending`]);
    s.report({ step: STEP.detect, output: "", done: false });
    s.report({ step: STEP.detect, output: "linux x64", done: true, plan: PLAN.linux });
    expect(root.querySelectorAll(".step").length).toBe(PLAN.linux.length);
    expect(states()[0]).toBe(`${STEP.detect}:done`);
    expect(states().slice(1).every((x) => x.endsWith(":pending"))).toBe(true);
    expect(root.querySelector(".step .out")!.textContent).toBe("linux x64");
  });

  it("updates each row in place: the same nodes, no redraw, focus and scroll kept", () => {
    const s = steps(root, FIRST_STEPS);
    s.report({ step: STEP.detect, output: "linux x64", done: true, plan: PLAN.linux });
    const before = [...root.children];
    const input = document.getElementById("host") as HTMLInputElement;
    input.focus();
    root.scrollTop = 37;
    const mutations: MutationRecord[] = [];
    const watch = new MutationObserver((m) => mutations.push(...m));
    watch.observe(root, { childList: true });
    s.report({ step: STEP.find, output: "", done: false });
    const loader = root.querySelector('[data-step="Find the bundled Manager"] .hl');
    expect(loader).not.toBeNull();
    s.report({ step: STEP.find, output: "", done: false });
    expect(root.querySelector('[data-step="Find the bundled Manager"] .hl')).toBe(loader);
    s.report({ step: STEP.find, output: "", done: true });
    s.report({ step: STEP.folders, output: "", done: false });
    expect([...root.children]).toEqual(before);
    expect(mutations).toEqual([]);
    expect(document.activeElement).toBe(input);
    expect(root.scrollTop).toBe(37);
    expect(states().slice(0, 4)).toEqual([`${STEP.detect}:done`, `${STEP.find}:done`, `${STEP.folders}:running`, `${STEP.upload}:pending`]);
    expect(root.querySelector('[data-step="Create folders"] .hl:not(.idle)')).not.toBeNull();
    expect(root.querySelector('[data-step="Find the bundled Manager"] svg.ic')).not.toBeNull();
  });

  it("marks the running step failed when the install stops, and every row done when it ends", () => {
    const s = steps(root, FIRST_STEPS);
    s.report({ step: STEP.detect, output: "windows x64", done: true, plan: PLAN.windows });
    s.report({ step: STEP.find, output: "", done: false });
    s.fail();
    expect(states()[1]).toBe(`${STEP.find}:failed`);
    expect(states()[2]).toBe(`${STEP.folders}:pending`);
    s.finish();
    expect(states().every((x) => x.endsWith(":done"))).toBe(true);
  });

  it("starts clean for a second run", () => {
    const s = steps(root, FIRST_STEPS);
    s.report({ step: STEP.detect, output: "linux x64", done: true, plan: PLAN.linux });
    s.clear();
    expect(states()).toEqual([`${STEP.detect}:pending`, `${STEP.find}:pending`]);
  });
});
