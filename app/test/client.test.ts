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

  it("aborting a request closes its connection, before and after the Manager answers", async () => {
    const closed: string[] = [];
    // /wait never answers; /part sends its headers and one chunk, then nothing
    const { client } = await manager((req, res) => {
      req.on("close", () => { if (!res.writableFinished) closed.push(req.url!); });
      if (req.url === "/part") { res.writeHead(200); res.write("{"); }
    });
    for (const path of ["/wait", "/part"]) {
      const ctl = new AbortController();
      const p = client.request("POST", path, { a: 1 }, true, ctl.signal);
      const failed = expect(p).rejects.toThrow(/abort/i);
      await new Promise((r) => setTimeout(r, 150));
      expect(closed).not.toContain(path);
      ctl.abort();
      await failed;
      await expect.poll(() => closed).toContain(path);
    }
  });

  it("hello needs no token", async () => {
    const { client } = await manager((req, res) => res.end(JSON.stringify({ auth: req.headers.authorization ?? null, product: "basalt-manager" })));
    expect(await client.hello()).toMatchObject({ auth: null, product: "basalt-manager" });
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
