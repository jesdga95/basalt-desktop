// Release verification: the signed manifest (minisign, Ed25519 over the BLAKE2b-512 of the file), artifact choice
// and hash-checked downloads.
import { createHash, createPublicKey, verify } from "node:crypto";
import { createWriteStream } from "node:fs";
import { rename, rm } from "node:fs/promises";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

export interface Artifact {
  name: string;
  kind: string;
  os: string;
  arch: string;
  size: number;
  sha256: string;
  url: string;
}

export interface Manifest {
  product: string;
  version: string;
  artifacts: Artifact[];
}

// DER prefix of an Ed25519 SubjectPublicKeyInfo, followed by the 32 key bytes.
const SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

interface MinisignKey {
  keynum: Buffer;
  key: Buffer;
}

/** The base64 line of a minisign file: the first line that is not an `untrusted comment:`. */
function dataLine(text: string): string {
  const line = text.split(/\r?\n/).find((l) => l.trim() !== "" && !l.startsWith("untrusted comment:"));
  if (!line) throw new Error("The minisign file has no key or signature line.");
  return line.trim();
}

export function parsePublicKey(text: string): MinisignKey {
  const raw = Buffer.from(dataLine(text), "base64");
  if (raw.length !== 42 || raw.subarray(0, 2).toString("latin1") !== "Ed") {
    throw new Error("The pinned release key is not a minisign Ed25519 public key.");
  }
  return { keynum: raw.subarray(2, 10), key: raw.subarray(10) };
}

function ed25519Verify(key: Buffer, message: Uint8Array, sig: Uint8Array): boolean {
  const pub = createPublicKey({ key: Buffer.concat([SPKI_PREFIX, key]), format: "der", type: "spki" });
  return verify(null, message, pub, sig);
}

/** Check `data` against its `.minisig` text and the pinned public key. Throws on anything but a valid signature. */
export function verifySignature(data: Uint8Array, sigText: string, pubText: string): void {
  const pub = parsePublicKey(pubText);
  const lines = sigText.split(/\r?\n/);
  const sigLine = lines.find((l, i) => i > 0 && l.trim() !== "" && !l.startsWith("trusted comment:"));
  const trusted = lines.find((l) => l.startsWith("trusted comment:"));
  const globalLine = trusted ? lines[lines.indexOf(trusted) + 1] : undefined;
  if (!sigLine || !trusted || !globalLine) throw new Error("The release signature file is incomplete: download it again.");
  const raw = Buffer.from(sigLine.trim(), "base64");
  if (raw.length !== 74) throw new Error("The release signature file is damaged: download it again.");
  if (raw.subarray(0, 2).toString("latin1") !== "ED") {
    throw new Error("The release signature does not use the prehashed Ed25519 algorithm (ED) that Basalt releases use.");
  }
  if (!raw.subarray(2, 10).equals(pub.keynum)) {
    throw new Error("The release was signed with a different key than the one pinned in this app. Do not install it.");
  }
  const sig = raw.subarray(10);
  const digest = createHash("blake2b512").update(data).digest();
  if (!ed25519Verify(pub.key, digest, sig)) throw new Error("The release signature is not valid. Do not install it.");
  const comment = Buffer.from(trusted.slice("trusted comment:".length).replace(/^ /, ""), "utf8");
  if (!ed25519Verify(pub.key, Buffer.concat([sig, comment]), Buffer.from(globalLine.trim(), "base64"))) {
    throw new Error("The trusted comment of the release signature is not valid. Do not install it.");
  }
}

/** Verify release.json against its signature, then parse it. */
export function verifyManifest(manifest: Uint8Array, sigText: string, pubText: string): Manifest {
  verifySignature(manifest, sigText, pubText);
  const m = JSON.parse(Buffer.from(manifest).toString("utf8")) as Manifest;
  if (m.product !== "basalt-desktop" || !Array.isArray(m.artifacts)) throw new Error("This is not a Basalt Desktop release manifest.");
  return m;
}

export function pickArtifact(m: Manifest, kind: string, os: string, arch: string): Artifact {
  const a = m.artifacts.find((x) => x.kind === kind && x.os === os && x.arch === arch);
  if (!a) throw new Error(`Release ${m.version} has no ${kind} for ${os} ${arch}.`);
  return a;
}

export async function fetchBytes(url: string): Promise<Buffer> {
  if (!url.startsWith("https://")) throw new Error(`Refusing to download ${url}: only https is allowed.`);
  const res = await fetch(url);
  if (!res.ok) throw new Error(`Download of ${url} failed: HTTP ${res.status}.`);
  return Buffer.from(await res.arrayBuffer());
}

/** Fetch release.json and its .minisig and verify them. */
export async function fetchManifest(url: string, pubText: string): Promise<Manifest> {
  const [manifest, sig] = await Promise.all([fetchBytes(url), fetchBytes(`${url}.minisig`)]);
  return verifyManifest(manifest, sig.toString("utf8"), pubText);
}

/** Download `url` to `dest`, which exists afterwards only when its SHA-256 is `sha256`. */
export async function download(url: string, dest: string, sha256: string, onProgress?: (done: number) => void): Promise<void> {
  if (!url.startsWith("https://")) throw new Error(`Refusing to download ${url}: only https is allowed.`);
  const res = await fetch(url);
  if (!res.ok || !res.body) throw new Error(`Download of ${url} failed: HTTP ${res.status}.`);
  const hash = createHash("sha256");
  let done = 0;
  const part = `${dest}.part`;
  try {
    const body = Readable.fromWeb(res.body as import("node:stream/web").ReadableStream);
    body.on("data", (c: Buffer) => {
      hash.update(c);
      done += c.length;
      onProgress?.(done);
    });
    await pipeline(body, createWriteStream(part, { mode: 0o755 }));
    const got = hash.digest("hex");
    if (got !== sha256.toLowerCase()) throw new Error(`The download of ${url} does not match its expected SHA-256 (got ${got}). It was deleted; try again later.`);
    await rename(part, dest);
  } catch (e) {
    await rm(part, { force: true });
    throw e;
  }
}
