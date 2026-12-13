import { describe, expect, it } from "vitest";
import { trackFullScreen } from "../src/renderer/fullscreen";

describe("full screen", () => {
  it("toggles the fs class as the window enters and leaves it", async () => {
    let push: (on: boolean) => void = () => undefined;
    const set = new Set<string>();
    const body = { classList: { toggle: (n: string, on: boolean) => (on ? set.add(n) : set.delete(n)) } };
    trackFullScreen({ isFullScreen: async () => true, onFullScreen: (cb) => { push = cb; return () => undefined; } }, body);
    await Promise.resolve();
    expect(set.has("fs")).toBe(true); // it was already full screen when the page loaded
    push(false);
    expect(set.has("fs")).toBe(false);
    push(true);
    expect(set.has("fs")).toBe(true);
  });
});
