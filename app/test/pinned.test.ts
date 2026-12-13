import https from "node:https";
import net from "node:net";
import tls from "node:tls";
import { afterEach, describe, expect, it } from "vitest";
import { WebSocketServer } from "ws";
import { openWebSocket, PinnedAgent, readText, send } from "../src/main/pinned";
import { makeCert } from "./tls-helper";

const cert = makeCert();
const closers: (() => void)[] = [];
afterEach(() => { while (closers.length) closers.pop()!(); });

function listen(server: net.Server): Promise<number> {
  closers.push(() => server.close());
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () => resolve((server.address() as net.AddressInfo).port)));
}

async function httpsServer() {
  const seen: string[] = [];
  const server = https.createServer({ key: cert.key, cert: cert.cert }, (req, res) => {
    seen.push(req.headers.authorization ?? "");
    res.end(JSON.stringify({ ok: true }));
  });
  const wss = new WebSocketServer({ server, path: "/m/v1/stream" });
  wss.on("connection", (ws) => ws.send(JSON.stringify({ type: "server", state: "running" })));
  closers.push(() => { wss.close(); server.closeAllConnections(); });
  return { port: await listen(server), seen };
}

describe("pinned https", () => {
  it("works with the matching fingerprint", async () => {
    const { port, seen } = await httpsServer();
    const agent = new PinnedAgent(cert.fingerprint);
    closers.push(() => agent.destroy());
    const res = await send({ host: "127.0.0.1", port, fingerprint: cert.fingerprint }, agent, { method: "GET", path: "/x", headers: { authorization: "Bearer t" } });
    expect(JSON.parse(await readText(res))).toEqual({ ok: true });
    expect(seen).toEqual(["Bearer t"]);
  });

  it("a DELETE with a body arrives with its length and its body", async () => {
    let got: { len?: string; body: string } | null = null;
    const server = https.createServer({ key: cert.key, cert: cert.cert }, async (req, res) => {
      got = { len: req.headers["content-length"], body: await readText(req) };
      res.end("{}");
    });
    closers.push(() => server.closeAllConnections());
    const port = await listen(server);
    const agent = new PinnedAgent(cert.fingerprint);
    closers.push(() => agent.destroy());
    const body = JSON.stringify({ file: "qwen4.basalt" });
    await readText(await send({ host: "127.0.0.1", port, fingerprint: cert.fingerprint }, agent, { method: "DELETE", path: "/m/v1/models/partial", headers: { "content-type": "application/json" }, body }));
    expect(got).toEqual({ len: String(body.length), body });
  });

  it("refuses a different certificate and the server receives no bytes", async () => {
    let received = 0;
    const server = tls.createServer({ key: cert.key, cert: cert.cert }, (s) => {
      s.on("data", (d) => { received += d.length; });
      s.on("error", () => {});
    });
    const port = await listen(server);
    const agent = new PinnedAgent("00".repeat(32));
    closers.push(() => agent.destroy());
    await expect(send({ host: "127.0.0.1", port, fingerprint: "00".repeat(32) }, agent, { method: "GET", path: "/", headers: { authorization: "Bearer secret" } }))
      .rejects.toThrow(/not the one this machine was paired with/);
    await new Promise((r) => setTimeout(r, 100));
    expect(received).toBe(0);
  });

  it("first contact reports the fingerprint seen", async () => {
    const { port } = await httpsServer();
    const agent = new PinnedAgent(null);
    closers.push(() => agent.destroy());
    await readText(await send({ host: "127.0.0.1", port, fingerprint: null }, agent, { method: "GET", path: "/" }));
    expect(agent.seen).toBe(cert.fingerprint);
  });

  it("pins websockets too", async () => {
    const { port } = await httpsServer();
    const target = { host: "127.0.0.1", port, fingerprint: cert.fingerprint };
    const agent = new PinnedAgent(cert.fingerprint);
    closers.push(() => agent.destroy());
    const ws = openWebSocket(target, agent, "/m/v1/stream", { authorization: "Bearer t" });
    const msg = await new Promise<string>((resolve, reject) => { ws.on("message", (d) => resolve(String(d))); ws.on("error", reject); });
    expect(JSON.parse(msg).state).toBe("running");
    ws.close();

    const bad = new PinnedAgent("11".repeat(32));
    closers.push(() => bad.destroy());
    const ws2 = openWebSocket(target, bad, "/m/v1/stream", {});
    await expect(new Promise((_, reject) => ws2.on("error", reject))).rejects.toThrow(/not the one/);
  });
});
