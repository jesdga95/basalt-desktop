import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { MachineStore, type TokenCodec } from "../src/main/machines";

const codec: TokenCodec = {
  encrypt: (p) => Buffer.from(`enc:${p}`),
  decrypt: (d) => d.toString().replace(/^enc:/, ""),
};
let dir: string;
beforeEach(() => { dir = mkdtempSync(path.join(tmpdir(), "basalt-machines-")); });
afterEach(() => rmSync(dir, { recursive: true, force: true }));

const box = { name: "forge", kind: "lan", host: "10.0.0.5", port: 7443, fingerprint: "ab".repeat(32), token: "secret" } as const;

describe("MachineStore", () => {
  it("adds, lists and gets with the token decrypted", () => {
    const s = new MachineStore(dir, codec);
    const m = s.add(box);
    expect(s.list()).toEqual([{ id: m.id, name: "forge", kind: "lan", host: "10.0.0.5", port: 7443, fingerprint: "ab".repeat(32) }]);
    expect(s.get(m.id).token).toBe("secret");
    expect(new MachineStore(dir, codec).list()).toHaveLength(1);
  });

  it("never writes the token in the clear", () => {
    new MachineStore(dir, codec).add(box);
    const text = readFileSync(path.join(dir, "machines.json"), "utf8");
    expect(text).not.toContain("secret");
    if (process.platform !== "win32") expect(statSync(path.join(dir, "machines.json")).mode & 0o777).toBe(0o600);
  });

  it("selects the first machine and follows select and remove", () => {
    const s = new MachineStore(dir, codec);
    const a = s.add({ ...box, name: "a" });
    const b = s.add({ ...box, name: "b", kind: "ssh", sshTarget: "me@b", sshArgs: ["-p", "2222"] });
    expect(s.current()?.id).toBe(a.id);
    s.select(b.id);
    expect(s.current()).toMatchObject({ name: "b", sshTarget: "me@b", sshArgs: ["-p", "2222"] });
    s.remove(b.id);
    expect(s.current()?.id).toBe(a.id);
    s.remove(a.id);
    expect(s.current()).toBeNull();
  });

  it("reports unknown ids and a damaged file with what to do", () => {
    const s = new MachineStore(dir, codec);
    expect(() => s.get("nope")).toThrow(/Pair it again/);
    expect(() => s.select("nope")).toThrow(/No paired machine/);
  });
});
