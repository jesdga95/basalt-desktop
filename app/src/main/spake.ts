// SPAKE2 on ristretto255 with key confirmation bound to the Manager's certificate fingerprint (docs/pairing.md).
import { ristretto255, ristretto255_hasher } from "@noble/curves/ed25519.js";
import { bytesToNumberLE, numberToBytesLE } from "@noble/curves/utils.js";
import { hmac } from "@noble/hashes/hmac.js";
import { sha256, sha512 } from "@noble/hashes/sha2.js";
import { concatBytes, randomBytes, utf8ToBytes } from "@noble/hashes/utils.js";

const Point = ristretto255.Point;
type Point = InstanceType<typeof Point>;
const ORDER: bigint = Point.Fn.ORDER;
const LABEL = "basalt-pair-v1";
const ALPHABET = "23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LEN = 9;

const M = ristretto255_hasher.deriveToCurve!(sha512(utf8ToBytes(`${LABEL} M`)));
const N = ristretto255_hasher.deriveToCurve!(sha512(utf8ToBytes(`${LABEL} N`)));

/** The code as the user may type it: upper case, separators dropped. Throws when it is not a code. */
export function normalizeCode(code: string): string {
  const c = code.replace(/[ .-]/g, "").toUpperCase();
  if (c.length !== CODE_LEN || [...c].some((ch) => !ALPHABET.includes(ch))) {
    throw new Error("That is not a pairing code: it has 9 letters and digits, shown as KX4 9TM R2Q on the machine.");
  }
  return c;
}

/** Scalar from a 32-byte little-endian encoding, reduced mod the group order. */
export function scalarFromBytes(b: Uint8Array): bigint {
  return bytesToNumberLE(b) % ORDER;
}

export function randomScalar(): bigint {
  return scalarFromBytes(randomBytes(64));
}

function passwordScalar(code: string): bigint {
  return bytesToNumberLE(sha512(utf8ToBytes(`${LABEL} w${code}`))) % ORDER;
}

/** The app's message X = x*G + w*M. */
export function clientMessage(code: string, x: bigint): Uint8Array {
  return Point.BASE.multiply(x).add(M.multiply(passwordScalar(code))).toBytes();
}

/** The session key Ke from the Manager's message Y. Throws when Y is not a valid point. */
export function clientKey(code: string, x: bigint, yMsg: Uint8Array): Uint8Array {
  const w = passwordScalar(code);
  const k = Point.fromBytes(yMsg).subtract(N.multiply(w)).multiply(x);
  const full = sha512(
    concatBytes(utf8ToBytes(`${LABEL} key`), clientMessage(code, x), yMsg, k.toBytes(), numberToBytesLE(w, 32)),
  );
  return full.slice(0, 32);
}

/** HMAC-SHA256(Ke, role || fingerprint): `role` is "server" or "client", `fp` the 32 raw bytes. */
export function confirm(ke: Uint8Array, role: "server" | "client", fp: Uint8Array): Uint8Array {
  return hmac(sha256, ke, concatBytes(utf8ToBytes(role), fp));
}

export function equalBytes(a: Uint8Array, b: Uint8Array): boolean {
  let diff = a.length ^ b.length;
  for (let i = 0; i < Math.min(a.length, b.length); i++) diff |= a[i]! ^ b[i]!;
  return diff === 0;
}
