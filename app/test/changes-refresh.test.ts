// @vitest-environment happy-dom
import { expect, it } from "vitest";
import { Changes } from "../src/renderer/views/changes";

it("refreshes an open diff even when line counts did not change", async () => {
  let diff = "first";
  const panel = new Changes({
    base: () => "/folder", folder: () => null, refresh: async () => {},
    req: async <T>(_: string, path: string) => (path.endsWith("/git")
      ? { staged: [], unstaged: [{ path: "a.txt", added: 1, removed: 1, code: "M" }] } : { diff }) as T,
  });
  await panel.load();
  expect(panel["diffs"].get("u:a.txt")).toBe("first");
  diff = "second";
  await panel.load();
  expect(panel["diffs"].get("u:a.txt")).toBe("second");
});
