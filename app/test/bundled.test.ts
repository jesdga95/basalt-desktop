import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { bundledManager } from "../src/main/bundled";
import { managerBinary } from "../src/main/local";

const dir = mkdtempSync(path.join(tmpdir(), "basalt-bundled-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
const env = { BASALT_MANAGERS_DIR: dir };
const sum = (s: string) => createHash("sha256").update(s).digest("hex");

describe("bundled Managers", () => {
  it("hands out a build whose checksum matches and never reaches for the network", () => {
    writeFileSync(path.join(dir, "basalt-manager-linux-x64"), "linux build");
    writeFileSync(path.join(dir, "basalt-manager-windows-x64.exe"), "windows build");
    writeFileSync(path.join(dir, "managers.json"), JSON.stringify({ "basalt-manager-linux-x64": sum("linux build"), "basalt-manager-windows-x64.exe": sum("windows build") }));
    expect(bundledManager(env, "linux", "x64")).toBe(path.join(dir, "basalt-manager-linux-x64"));
    expect(managerBinary(env, "windows", "x64")).toBe(path.join(dir, "basalt-manager-windows-x64.exe"));
  });
  it("refuses a build that was changed, and a platform it does not have", () => {
    writeFileSync(path.join(dir, "basalt-manager-linux-x64"), "tampered");
    expect(() => bundledManager(env, "linux", "x64")).toThrow(/checksum/);
    expect(() => bundledManager(env, "linux", "arm64")).toThrow(/no Manager for linux arm64/);
  });
});
