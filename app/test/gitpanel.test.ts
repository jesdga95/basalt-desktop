import { describe, expect, it } from "vitest";
import { age, branchProblem, commitLabel, splitPath } from "../src/renderer/gitfmt";

describe("the Changes panel's words", () => {
  it("says what the commit takes: the staged files when any are, else everything", () => {
    expect(commitLabel(2)).toBe("Commit 2 staged");
    expect(commitLabel(1)).toBe("Commit 1 staged");
    expect(commitLabel(0)).toBe("Commit all");
  });
  it("gives a commit's age in plain words", () => {
    const now = Date.UTC(2026, 11, 13, 12), s = now / 1000;
    expect(age(s - 20, now)).toBe("Just now");
    expect(age(s - 5 * 60, now)).toBe("5 min ago");
    expect(age(s - 3 * 3600, now)).toBe("3 h ago");
    expect(age(s - 26 * 3600, now)).toBe("Yesterday");
    expect(age(s - 4 * 86400, now)).toBe("4 days ago");
    expect(age(s - 90 * 86400, now)).toMatch(/2026/);
  });
  it("splits a path into its folder and its name", () => {
    expect(splitPath("src/app/main.ts")).toEqual(["src/app/", "main.ts"]);
    expect(splitPath("README.md")).toEqual(["", "README.md"]);
  });
  it("turns down the branch names git does not take", () => {
    expect(branchProblem("")).toBe("Give it a name.");
    for (const bad of ["has space", "a..b", "-x", "x/", "x.lock", "a~1", "a:b", "a@{1}"]) expect(branchProblem(bad), bad).not.toBe("");
    for (const ok of ["topic", "fix/login-page", "v1.2"]) expect(branchProblem(ok), ok).toBe("");
  });
});
