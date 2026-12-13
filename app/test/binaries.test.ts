import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { managerPath } from "../src/main/binaries";

const res = mkdtempSync(path.join(tmpdir(), "basalt-bin-"));
afterAll(() => rmSync(res, { recursive: true, force: true }));
const sum = (s: string) => createHash("sha256").update(s).digest("hex");
const put = (dir: string, name: string, body: string) => { mkdirSync(path.join(res, "bin", dir), { recursive: true }); writeFileSync(path.join(res, "bin", dir, name), body); };

describe("the bundled Manager", () => {
  it("is handed out when its checksum is in the manifest", () => {
    put("linux-x64", "basalt-manager", "linux build");
    put("windows-x64", "basalt-manager.exe", "windows build");
    writeFileSync(path.join(res, "bin", "manifest.json"), JSON.stringify({ "linux-x64/basalt-manager": sum("linux build"), "windows-x64/basalt-manager.exe": sum("windows build") }));
    expect(managerPath({}, res, "linux", "x64")).toBe(path.join(res, "bin", "linux-x64", "basalt-manager"));
    expect(managerPath({}, res, "windows", "x64")).toBe(path.join(res, "bin", "windows-x64", "basalt-manager.exe"));
  });
  it("is refused when it was changed or is missing from the manifest, and a platform the app does not carry", () => {
    put("linux-x64", "basalt-manager", "tampered");
    expect(() => managerPath({}, res, "linux", "x64")).toThrow(/checksum/);
    put("linux-arm64", "basalt-manager", "unlisted");
    expect(() => managerPath({}, res, "linux", "arm64")).toThrow(/checksum/);
    expect(() => managerPath({}, res, "macos", "arm64")).toThrow(/does not include/);
  });
  it("takes the environment's own build without the manifest", () => {
    expect(managerPath({ BASALT_MANAGER_BIN: "/dev/build" }, res, process.platform === "win32" ? "windows" : process.platform === "darwin" ? "macos" : "linux", process.arch)).toBe("/dev/build");
  });
});
