// LAN discovery: Managers with LAN on announce `_basalt-manager._tcp` over mDNS. The app lists what answers in a short
// browse; pairing still takes the code the box shows, which also proves the certificate.
import net from "node:net";
import { Bonjour, type Service } from "bonjour-service";
import type { FoundManager } from "../shared/api";

const BROWSE_MS = 2500;

/** A private address (RFC 1918 or IPv6 unique local); discovery never offers anything else. */
export function privateAddress(ip: string): boolean {
  if (net.isIPv4(ip)) {
    const [a, b] = ip.split(".").map(Number);
    return a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168);
  }
  return net.isIPv6(ip) && /^f[cd]/i.test(ip);
}

/** One announcement as a pairing target: its first private IPv4 address, else its first private IPv6 one. */
export function foundManager(s: Pick<Service, "name" | "port" | "addresses" | "txt">): FoundManager | null {
  const addrs = (s.addresses ?? []).filter(privateAddress);
  const host = addrs.find((a) => net.isIPv4(a)) ?? addrs[0];
  const txt = (s.txt ?? {}) as Record<string, unknown>;
  if (!host || typeof txt.fp !== "string") return null;
  return { name: s.name, host, port: s.port, fingerprint: txt.fp, version: typeof txt.v === "string" ? txt.v : "", gpus: typeof txt.gpus === "string" ? txt.gpus.split(",").map((g) => g.trim()).filter(Boolean) : [] };
}

/** Browse the network for `ms` and answer each Manager once, by fingerprint. */
export async function discover(ms = BROWSE_MS): Promise<FoundManager[]> {
  // the end-to-end smoke has no mDNS to browse: BASALT_E2E_FOUND is the JSON list a browse would have answered
  if (process.env.BASALT_E2E_FOUND) return JSON.parse(process.env.BASALT_E2E_FOUND) as FoundManager[];
  const bonjour = new Bonjour();
  const found = new Map<string, FoundManager>();
  const browser = bonjour.find({ type: "basalt-manager", protocol: "tcp" }, (s: Service) => {
    const m = foundManager(s);
    if (m) found.set(m.fingerprint, m);
  });
  await new Promise((r) => setTimeout(r, ms));
  browser.stop();
  await new Promise<void>((r) => bonjour.destroy(() => r()));
  return [...found.values()].sort((a, b) => a.name.localeCompare(b.name));
}
