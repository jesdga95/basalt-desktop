import { type RequestListener } from "node:http";
import https from "node:https";
import type net from "node:net";
import { afterEach, describe, expect, it } from "vitest";
import { WebSocketServer, type WebSocket as ServerSocket } from "ws";
import { ManagerClient } from "../src/main/client";
import { makeCert } from "./tls-helper";

const cert = makeCert();
const closers: (() => void)[] = [];
afterEach(() => { while (closers.length) closers.pop()!(); });

async function manager(handler: RequestListener) {
  const server = https.createServer({ key: cert.key, cert: cert.cert }, handler);
  const wss = new WebSocketServer({ server, path: "/m/v1/stream" });
  const sockets: ServerSocket[] = [];
  wss.on("connection", (ws) => { sockets.push(ws); ws.send(JSON.stringify({ type: "config", version: sockets.length })); });
  closers.push(() => { wss.close(); server.closeAllConnections(); server.close(); });
  const port = await new Promise<number>((r) => server.listen(0, "127.0.0.1", () => r((server.address() as net.AddressInfo).port)));
  const client = new ManagerClient({ host: "127.0.0.1", port, fingerprint: cert.fingerprint, token: "tok" });
  closers.push(() => client.close());
  return { client, sockets };
}

describe("ManagerClient", () => {
  it("sends the bearer token, parses JSON and throws the Manager's error text", async () => {
    const { client } = await manager((req, res) => {
      if (req.headers.authorization !== "Bearer tok") { res.statusCode = 401; res.end('{"error":"no token"}'); return; }
      if (req.url === "/m/v1/config") { res.statusCode = 400; res.end('{"error":"bad config: fix line 3"}'); return; }
      res.end(JSON.stringify({ path: req.url, method: req.method }));
    });
    expect(await client.request("GET", "/m/v1/machine")).toEqual({ path: "/m/v1/machine", method: "GET" });
    await expect(client.request("PUT", "/m/v1/config", { text: "x" })).rejects.toThrow("bad config: fix line 3");
  });

  it("hello needs no token", async () => {
    const { client } = await manager((req, res) => res.end(JSON.stringify({ auth: req.headers.authorization ?? null, product: "basalt-manager" })));
    expect(await client.hello()).toMatchObject({ auth: null, product: "basalt-manager" });
  });

  it("streams chat frames until [DONE]", async () => {
    let seen: Record<string, unknown> = {};
    const { client } = await manager((req, res) => {
      let b = "";
      req.on("data", (d) => (b += d));
      req.on("end", () => {
        seen = JSON.parse(b);
        res.setHeader("content-type", "text/event-stream");
        res.write('data: {"n":1}\n\n');
        setTimeout(() => res.write('data: {"n":2}\n\nda'), 10);
        setTimeout(() => res.end('ta: [DONE]\n\n'), 20);
      });
    });
    const got: unknown[] = [];
    await client.chat({ messages: [] }, (d) => got.push(d));
    expect(got).toEqual([{ n: 1 }, { n: 2 }]);
    expect(seen.stream).toBe(true);
  });

  it("reports a truncated chat and an engine error", async () => {
    let mode = 0;
    const { client } = await manager((req, res) => {
      req.resume();
      if (mode++ === 0) { res.end('data: {"n":1}\n\n'); return; }
      res.statusCode = 503;
      res.end('{"error":{"message":"no model loaded"}}');
    });
    await expect(client.chat({}, () => {})).rejects.toThrow(/before the reply was finished/);
    await expect(client.chat({}, () => {})).rejects.toThrow("no model loaded");
  });

  it("aborts a chat", async () => {
    const { client } = await manager((req, res) => { req.resume(); res.write("data: {}\n\n"); });
    const ac = new AbortController();
    const p = client.chat({}, () => ac.abort(), ac.signal);
    await expect(p).rejects.toThrow();
  });

  it("stream delivers messages and reconnects after the server drops it", async () => {
    const { client, sockets } = await manager((_q, res) => res.end("{}"));
    const versions: unknown[] = [];
    const states: string[] = [];
    const h = client.stream((m) => versions.push(m.version), { backoffMs: [10, 20], onStatus: (s) => states.push(s.state) });
    closers.push(() => h.close());
    await expect.poll(() => versions).toEqual([1]);
    sockets[0]!.terminate();
    await expect.poll(() => versions).toEqual([1, 2]);
    expect(states).toEqual(["open", "reconnecting", "open"]);
  });
});
