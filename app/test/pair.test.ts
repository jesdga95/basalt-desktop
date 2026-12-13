import https from "node:https";
import type net from "node:net";
import { ristretto255, ristretto255_hasher } from "@noble/curves/ed25519.js";
import { bytesToNumberLE, numberToBytesLE } from "@noble/curves/utils.js";
import { sha512 } from "@noble/hashes/sha2.js";
import { concatBytes, utf8ToBytes } from "@noble/hashes/utils.js";
import { afterEach, describe, expect, it } from "vitest";
import { pairLan } from "../src/main/pair";
import { confirm, randomScalar } from "../src/main/spake";
import { makeCert } from "./tls-helper";

const Point = ristretto255.Point;
const ORDER: bigint = Point.Fn.ORDER;
const M = ristretto255_hasher.deriveToCurve!(sha512(utf8ToBytes("basalt-pair-v1 M")));
const N = ristretto255_hasher.deriveToCurve!(sha512(utf8ToBytes("basalt-pair-v1 N")));
const cert = makeCert();
const closers: (() => void)[] = [];
afterEach(() => { while (closers.length) closers.pop()!(); });

/** The Manager's side of the exchange, written straight from docs/pairing.md. */
async function fakeManager(code: string, fpHex: string) {
  const w = bytesToNumberLE(sha512(utf8ToBytes(`basalt-pair-v1 w${code}`))) % ORDER;
  const y = randomScalar();
  let ke = new Uint8Array();
  const fp = new Uint8Array(Buffer.from(fpHex, "hex"));
  const server = https.createServer({ key: cert.key, cert: cert.cert }, (req, res) => {
    let b = "";
    req.on("data", (d) => (b += d));
    req.on("end", () => {
      const body = JSON.parse(b);
      res.setHeader("content-type", "application/json");
      if (req.url === "/m/v1/pair/start") {
        const xMsg = new Uint8Array(Buffer.from(body.X, "base64url"));
        const yMsg = Point.BASE.multiply(y).add(N.multiply(w)).toBytes();
        const k = Point.fromBytes(xMsg).subtract(M.multiply(w)).multiply(y).toBytes();
        ke = sha512(concatBytes(utf8ToBytes("basalt-pair-v1 key"), xMsg, yMsg, k, numberToBytesLE(w, 32))).slice(0, 32);
        res.end(JSON.stringify({ session: "s1", Y: Buffer.from(yMsg).toString("base64url"), confirm: Buffer.from(confirm(ke, "server", fp)).toString("base64url") }));
      } else if (Buffer.from(confirm(ke, "client", fp)).toString("base64url") === body.confirm) {
        res.end(JSON.stringify({ token: "device-token", device: "d_1" }));
      } else {
        res.statusCode = 403;
        res.end('{"error":"confirmation failed"}');
      }
    });
  });
  closers.push(() => { server.closeAllConnections(); server.close(); });
  return new Promise<number>((r) => server.listen(0, "127.0.0.1", () => r((server.address() as net.AddressInfo).port)));
}

describe("pairLan", () => {
  it("pairs with the right code and returns the fingerprint seen", async () => {
    const port = await fakeManager("KX49TMR2Q", cert.fingerprint);
    const got = await pairLan("127.0.0.1", port, "kx4 9tm r2q", "laptop");
    expect(got).toEqual({ token: "device-token", device: "d_1", fingerprint: cert.fingerprint });
  });

  it("stops on a wrong code", async () => {
    const port = await fakeManager("KX49TMR2Q", cert.fingerprint);
    await expect(pairLan("127.0.0.1", port, "KX49TMR2R", "laptop")).rejects.toThrow(/does not match/);
  });

  it("stops when the server bound a different certificate", async () => {
    const port = await fakeManager("KX49TMR2Q", "ab".repeat(32));
    await expect(pairLan("127.0.0.1", port, "KX49TMR2Q", "laptop")).rejects.toThrow(/does not match/);
  });
});
