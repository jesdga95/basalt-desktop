import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { clientKey, clientMessage, confirm, equalBytes, normalizeCode, scalarFromBytes } from "../src/main/spake";

const vector = JSON.parse(readFileSync(path.join(__dirname, "../../manager/src/pair/vector.json"), "utf8"));
const unhex = (h: string) => Uint8Array.from(Buffer.from(h, "hex"));
const hex = (b: Uint8Array) => Buffer.from(b).toString("hex");

describe("spake against the Manager test vector", () => {
  const x = scalarFromBytes(unhex(vector.x));
  it("reproduces X", () => {
    expect(hex(clientMessage(vector.code, x))).toBe(vector.X);
  });
  it("reproduces Ke from Y", () => {
    expect(hex(clientKey(vector.code, x, unhex(vector.Y)))).toBe(vector.Ke);
  });
  it("reproduces both confirmations", () => {
    const ke = unhex(vector.Ke);
    expect(hex(confirm(ke, "server", unhex(vector.fp)))).toBe(vector.server_confirm);
    expect(hex(confirm(ke, "client", unhex(vector.fp)))).toBe(vector.client_confirm);
  });
  it("a wrong code gives a different key", () => {
    expect(hex(clientKey("KX49TMR2R", x, unhex(vector.Y)))).not.toBe(vector.Ke);
  });
});

describe("codes", () => {
  it("normalizes what the user types", () => {
    expect(normalizeCode("kx4 9tm-r2.q")).toBe("KX49TMR2Q");
  });
  it("refuses anything that is not a code", () => {
    expect(() => normalizeCode("KX49TMR2")).toThrow(/pairing code/);
    expect(() => normalizeCode("KX49TMR20")).toThrow(/pairing code/);
  });
  it("compares bytes", () => {
    expect(equalBytes(unhex("0102"), unhex("0102"))).toBe(true);
    expect(equalBytes(unhex("0102"), unhex("0103"))).toBe(false);
  });
});
