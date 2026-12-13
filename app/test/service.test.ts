import { mkdtempSync, rmSync } from "node:fs";
import https from "node:https";
import type net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { WebSocketServer } from "ws";
import type { ChatEvent, StreamMessage } from "../src/shared/api";
import { Service } from "../src/main/service";
import { makeCert } from "./tls-helper";

const tunnels: { target: string; args: string[]; remotePort: number; closed: boolean }[] = [];
let tunnelTo = 0;
vi.mock("../src/main/ssh", async (orig) => ({
  ...(await orig<typeof import("../src/main/ssh")>()),
  openTunnel: async (t: { target: string; args: string[] }, remotePort: number) => {
    const rec = { ...t, remotePort, closed: false };
    tunnels.push(rec);
    return { port: tunnelTo, isOpen: () => !rec.closed, close: () => { rec.closed = true; } };
  },
}));

const cert = makeCert();
const closers: (() => void)[] = [];
let dir: string;
let service: Service;
beforeEach(() => {
  dir = mkdtempSync(path.join(tmpdir(), "basalt-service-"));
  service = new Service({ userData: dir, codec: { encrypt: (s) => Buffer.from(s), decrypt: (b) => b.toString() }, hostname: "test" });
  closers.push(() => service.shutdown(), () => rmSync(dir, { recursive: true, force: true }));
});
afterEach(() => { while (closers.length) closers.pop()!(); });

/** A Manager that names itself in every answer, stream message and chat reply. */
async function fakeManager(name: string) {
  const server = https.createServer({ key: cert.key, cert: cert.cert }, (req, res) => {
    req.resume();
    if (req.url === "/v1/chat/completions") { res.end(`data: {"from":"${name}"}\n\ndata: [DONE]\n\n`); return; }
    res.end(JSON.stringify({ name, auth: req.headers.authorization }));
  });
  const wss = new WebSocketServer({ server, path: "/m/v1/stream" });
  wss.on("connection", (ws) => ws.send(JSON.stringify({ type: "server", state: name })));
  closers.push(() => { wss.close(); server.closeAllConnections(); server.close(); });
  return new Promise<number>((r) => server.listen(0, "127.0.0.1", () => r((server.address() as net.AddressInfo).port)));
}

const lan = (name: string, port: number) => ({ name, kind: "lan" as const, host: "127.0.0.1", port, fingerprint: cert.fingerprint, token: `tok-${name}` });

describe("Service", () => {
  it("asks for a machine first", async () => {
    await expect(service.request("GET", "/m/v1/machine")).rejects.toThrow(/Pair a machine first/);
  });

  it("sends requests to the selected machine with its token", async () => {
    const a = service.store.add(lan("a", await fakeManager("a")));
    const b = service.store.add(lan("b", await fakeManager("b")));
    expect(await service.request("GET", "/x")).toEqual({ name: "a", auth: "Bearer tok-a" });
    service.selectMachine(b.id);
    expect(await service.request("GET", "/x")).toEqual({ name: "b", auth: "Bearer tok-b" });
    service.removeMachine(b.id);
    expect(service.currentMachine()?.id).toBe(a.id);
  });

  it("streams chat events and ends with done", async () => {
    service.store.add(lan("a", await fakeManager("a")));
    const events: ChatEvent[] = [];
    const finished = new Promise<void>((r) => void service.chat(7, { messages: [] }, (e) => { events.push(e); if (e.type !== "chunk") r(); }));
    await finished;
    expect(events).toEqual([{ id: 7, type: "chunk", data: { from: "a" } }, { id: 7, type: "done" }]);
  });

  it("reports a chat error as an event", async () => {
    service.store.add(lan("a", await fakeManager("a")));
    const server = https.createServer({ key: cert.key, cert: cert.cert }, (req, res) => { req.resume(); res.statusCode = 503; res.end('{"error":"no model loaded"}'); });
    const port = await new Promise<number>((r) => server.listen(0, "127.0.0.1", () => r((server.address() as net.AddressInfo).port)));
    closers.push(() => { server.closeAllConnections(); server.close(); });
    const m = service.store.add(lan("down", port));
    service.selectMachine(m.id);
    const events: ChatEvent[] = [];
    await new Promise<void>((r) => void service.chat(1, {} as never, (e) => { events.push(e); r(); }));
    expect(events).toEqual([{ id: 1, type: "error", error: "no model loaded" }]);
  });

  it("asks another machine than the selected one when told to", async () => {
    const a = service.store.add(lan("a", await fakeManager("a")));
    const b = service.store.add(lan("b", await fakeManager("b")));
    service.selectMachine(a.id);
    expect(await service.request("GET", "/x")).toMatchObject({ name: "a" });
    expect(await service.request("GET", "/x", undefined, b.id)).toMatchObject({ name: "b" });
  });

  it("shares one stream and follows the selected machine", async () => {
    const a = service.store.add(lan("a", await fakeManager("a")));
    const b = service.store.add(lan("b", await fakeManager("b")));
    service.selectMachine(a.id);
    const got: StreamMessage[] = [];
    const unsub = service.subscribe((m) => got.push(m), () => {});
    await expect.poll(() => got.map((m) => m.state)).toEqual(["a"]);
    service.selectMachine(b.id);
    await expect.poll(() => got.map((m) => m.state)).toEqual(["a", "b"]);
    unsub();
  });

  it("reaches an ssh machine through a tunnel and not a lan one", async () => {
    tunnelTo = await fakeManager("t");
    const m = service.store.add({ name: "t", kind: "ssh", host: "far.example", port: 7443, fingerprint: cert.fingerprint, token: "tok-t", sshTarget: "me@far.example", sshArgs: ["-p", "2222"] });
    service.selectMachine(m.id);
    expect(await service.request("GET", "/x")).toEqual({ name: "t", auth: "Bearer tok-t" });
    expect(tunnels).toEqual([{ target: "me@far.example", args: ["-p", "2222"], remotePort: 7443, closed: false }]);
    await service.request("GET", "/x");
    expect(tunnels).toHaveLength(1);
    service.shutdown();
    expect(tunnels[0]!.closed).toBe(true);
  });

  it("opens one tunnel for requests that start together", async () => {
    tunnels.length = 0;
    tunnelTo = await fakeManager("t");
    const m = service.store.add({ name: "t", kind: "ssh", host: "far.example", port: 7443, fingerprint: cert.fingerprint, token: "tok-t", sshTarget: "me@far.example", sshArgs: [] });
    service.selectMachine(m.id);
    await Promise.all([service.request("GET", "/a"), service.request("GET", "/b"), service.request("GET", "/c")]);
    expect(tunnels).toHaveLength(1);
  });
});
