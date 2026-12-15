import { describe, expect, it } from "vitest";
import { startPage } from "../src/renderer/startpage";
import type { SetupState } from "../src/renderer/store";

const st = (state: string, engine_only = false): SetupState => ({ state, lanes: [], engine_only });

describe("where a machine opens", () => {
  it("opens the first run with no engine, whatever else is true", () => {
    expect(startPage(null, false, null, false)).toBe("first");
    expect(startPage(undefined, true, st("done"), true)).toBe("first");
  });
  it("opens the Models page with an engine, no model and no setup in flight", () => {
    expect(startPage("v1", false, null, false)).toBe("models");
    expect(startPage("v1", false, st("idle"), false)).toBe("models");
    expect(startPage("v1", false, st("done", true), false)).toBe("models");
  });
  it("keeps a running or failed setup on the first run, an engine-only one too", () => {
    for (const only of [false, true]) {
      expect(startPage("v1", false, st("running", only), false)).toBe("first");
      expect(startPage("v1", false, st("failed", only), false)).toBe("first");
    }
    expect(startPage("v1", false, st("done", false), false)).toBe("first");
  });
  it("opens the chat or the Engine page once a model is configured", () => {
    expect(startPage("v1", true, st("running"), true)).toBe("chat");
    expect(startPage("v1", true, null, false)).toBe("engine");
  });
});
