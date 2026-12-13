import { describe, expect, it } from "vitest";
import { foundManager, privateAddress } from "../src/main/discover";

describe("discovery", () => {
  it("offers private addresses only", () => {
    for (const ip of ["10.0.0.2", "172.16.4.1", "172.31.255.1", "192.168.1.40", "fd12::1"]) expect(privateAddress(ip)).toBe(true);
    for (const ip of ["8.8.8.8", "172.32.0.1", "127.0.0.1", "169.254.1.1", "2001:db8::1", "fe80::1", "box.local"]) expect(privateAddress(ip)).toBe(false);
  });

  it("turns an announcement into a pairing target, IPv4 first", () => {
    const m = foundManager({ name: "forge", port: 7443, addresses: ["fd12::1", "8.8.8.8", "192.168.1.40"], txt: { fp: "ab12", v: "0.1.0", gpus: "RTX 5090,RTX 5060 Ti" } });
    expect(m).toEqual({ name: "forge", host: "192.168.1.40", port: 7443, fingerprint: "ab12", version: "0.1.0", gpus: ["RTX 5090", "RTX 5060 Ti"] });
  });

  it("skips announcements without a private address or a fingerprint", () => {
    expect(foundManager({ name: "a", port: 1, addresses: ["8.8.8.8"], txt: { fp: "x" } })).toBeNull();
    expect(foundManager({ name: "b", port: 1, addresses: ["10.0.0.2"], txt: {} })).toBeNull();
  });
});
