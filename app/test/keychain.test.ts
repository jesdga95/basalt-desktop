import { describe, expect, it } from "vitest";
import { keychainCodec, type SafeStorageLike } from "../src/main/keychain";
import { MachineStore } from "../src/main/machines";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

/** A keychain stand-in: the stored bytes are the plain text behind a marker, as the sync and async calls share one format. */
const fake = (available = true, rotate = 0): SafeStorageLike & { reads: number } => {
  const s = { reads: 0 } as SafeStorageLike & { reads: number };
  s.isAsyncEncryptionAvailable = async () => available;
  s.encryptStringAsync = async (p) => Buffer.from(`kc:${p}`);
  s.decryptStringAsync = async (b) => ({ shouldReEncrypt: s.reads++ < rotate, result: b.toString().replace(/^kc:/, "") });
  return s;
};

describe("the keychain codec", () => {
  it("round-trips a token through the async calls", async () => {
    const c = keychainCodec(fake());
    expect(await c.decrypt(await c.encrypt("tok-1"))).toBe("tok-1");
  });
  it("reads tokens an earlier version stored with the synchronous call (same bytes)", async () => {
    // encryptString and encryptStringAsync write one format: bytes made by the old call decrypt through the new one
    const old = Buffer.from("kc:legacy-token");
    expect(await keychainCodec(fake()).decrypt(old)).toBe("legacy-token");
  });
  it("refuses to store when the keychain is missing, and says what to do", async () => {
    await expect(keychainCodec(fake(false)).encrypt("x")).rejects.toThrow(/OS keychain is not available.*gnome-keyring or kwallet/);
  });
  it("reads again once when the key was rotated", async () => {
    const s = fake(true, 1);
    expect(await keychainCodec(s).decrypt(Buffer.from("kc:t"))).toBe("t");
    expect(s.reads).toBe(2);
  });
  it("stores a machine's token encrypted and reads it back through the store", async () => {
    const dir = mkdtempSync(path.join(tmpdir(), "basalt-kc-"));
    try {
      const store = new MachineStore(dir, keychainCodec(fake()));
      const m = await store.add({ name: "forge", kind: "lan", host: "10.0.0.5", port: 7443, fingerprint: "ab".repeat(32), token: "secret" });
      expect((await store.get(m.id)).token).toBe("secret");
    } finally { rmSync(dir, { recursive: true, force: true }); }
  });
});
