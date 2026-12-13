import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import type net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { describe, expect, it, vi } from "vitest";
import { download, pickArtifact, verifyManifest, verifySignature, type Manifest } from "../src/main/release";

// Fixtures were made once by basalt-sign with a throwaway key; only the public keys, the manifest and its signature are kept.
const fx = (n: string) => readFileSync(path.join(__dirname, "fixtures", n));
const pub = fx("signer.pub").toString();
const otherPub = fx("other.pub").toString();
const manifest = fx("release.json");
const sig = fx("release.json.minisig").toString();

describe("release verification", () => {
  it("accepts a manifest signed with the pinned key", () => {
    const m = verifyManifest(manifest, sig, pub);
    expect(m.version).toBe("0.1.0");
    expect(pickArtifact(m, "manager", "windows", "x64").name).toBe("basalt-manager-windows-x64.exe");
    expect(() => pickArtifact(m, "manager", "macos", "arm64")).toThrow(/no manager for macos arm64/);
  });

  it("refuses a different key", () => {
    expect(() => verifySignature(manifest, sig, otherPub)).toThrow(/different key/);
  });

  it("refuses changed data", () => {
    expect(() => verifySignature(Buffer.concat([manifest, Buffer.from(" ")]), sig, pub)).toThrow(/not valid/);
  });

  it("refuses a changed trusted comment", () => {
    expect(() => verifySignature(manifest, sig.replace("trusted comment: file:", "trusted comment: evil:"), pub)).toThrow(/trusted comment/);
  });

  it("refuses the legacy (non-prehashed) algorithm", () => {
    const lines = sig.split("\n");
    const raw = Buffer.from(lines[1]!, "base64");
    raw.write("Ed", 0, "latin1");
    lines[1] = raw.toString("base64");
    expect(() => verifySignature(manifest, lines.join("\n"), pub)).toThrow(/prehashed/);
  });

  it("refuses a truncated signature file", () => {
    expect(() => verifySignature(manifest, sig.split("\n").slice(0, 2).join("\n"), pub)).toThrow(/incomplete/);
  });
});

describe("pinned release key", () => {
  it("is a minisign Ed25519 key", () => {
    const text = readFileSync(path.join(__dirname, "../resources/release.pub"), "utf8");
    expect(() => verifySignature(Buffer.from("x"), "untrusted comment: x\nAAAA\ntrusted comment: t\nAAAA", text)).toThrow(/damaged/);
  });
});

describe("pickArtifact", () => {
  it("picks by kind, os and arch", () => {
    const m: Manifest = { product: "basalt-desktop", version: "1", artifacts: [{ name: "a", kind: "manager", os: "linux", arch: "x64", size: 1, sha256: "", url: "" }] };
    expect(pickArtifact(m, "manager", "linux", "x64").name).toBe("a");
  });
});

describe("download", () => {
  const payload = Buffer.from("manager bytes");
  const sha = createHash("sha256").update(payload).digest("hex");

  async function withServer(run: (url: string) => Promise<void>) {
    const server = createServer((_q, res) => res.end(payload));
    const port = await new Promise<number>((r) => server.listen(0, "127.0.0.1", () => r((server.address() as net.AddressInfo).port)));
    // The downloader only talks https; route its fetch to the plain test server.
    const real = globalThis.fetch;
    vi.stubGlobal("fetch", (u: string) => real(u.replace("https://example.invalid", `http://127.0.0.1:${port}`)));
    try { await run("https://example.invalid/file"); } finally { vi.unstubAllGlobals(); server.close(); }
  }

  it("keeps a file whose hash matches", async () => {
    const d = mkdtempSync(path.join(tmpdir(), "basalt-dl-"));
    await withServer(async (url) => {
      await download(url, path.join(d, "ok"), sha);
      expect(readFileSync(path.join(d, "ok"))).toEqual(payload);
    });
    rmSync(d, { recursive: true });
  });

  it("deletes a file whose hash does not match", async () => {
    const d = mkdtempSync(path.join(tmpdir(), "basalt-dl-"));
    await withServer(async (url) => {
      await expect(download(url, path.join(d, "bad"), "00".repeat(32))).rejects.toThrow(/does not match/);
      expect(existsSync(path.join(d, "bad"))).toBe(false);
      expect(existsSync(path.join(d, "bad.part"))).toBe(false);
    });
    rmSync(d, { recursive: true });
  });

  it("refuses plain http", async () => {
    await expect(download("http://example.invalid/x", "/nonexistent/x", sha)).rejects.toThrow(/only https/);
  });
});
