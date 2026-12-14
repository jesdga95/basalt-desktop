import { describe, expect, it } from "vitest";
import { OUTPUTS, promptHint, TIMEOUTS } from "../src/renderer/agentsettings";

describe("agent settings", () => {
  it("offers the command timeouts in seconds, 0 for no limit, and the output sizes in KB the agent accepts", () => {
    expect(TIMEOUTS.map((t) => [t.value, t.label])).toEqual([["60", "1 min"], ["300", "5 min"], ["600", "10 min"], ["1800", "30 min"], ["3600", "1 hour"], ["0", "No limit"]]);
    expect(OUTPUTS.map((o) => o.value)).toEqual(["4", "16", "64", "256"]);
  });
  it("says what the system prompt holds in its first line, cut when long", () => {
    expect(promptHint("")).toBe("Added to the agent's prompt in every chat");
    expect(promptHint("  Reply in French.\nKeep it short.")).toBe("Added to the agent's prompt in every chat: Reply in French.");
    expect(promptHint("x".repeat(80))).toMatch(/: x{47}\.\.\.$/);
  });
});
