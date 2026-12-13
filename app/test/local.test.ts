import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import https from "node:https";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { LocalManager } from "../src/main/local";
import { makeCert } from "./tls-helper";

const cert = makeCert();
const cleanup: (() => void)[] = [];
afterEach(() => { while (cleanup.length) cleanup.pop()!(); });

function freePort(): Promise<number> {
  return new Promise((resolve) => {
    const s = net.createServer().listen(0, "127.0.0.1", () => { const p = (s.address() as net.AddressInfo).port; s.close(() => resolve(p)); });
  });
}

// A stand-in for basalt-manager: `serve --port N` answers hello, `pair` prints one JSON line.
function fakeBinary(dir: string, serveExits = false): string {
  const file = path.join(dir, "basalt-manager");
  writeFileSync(file, `#!${process.execPath}
const [cmd, ...rest] = process.argv.slice(2);
const arg = (n) => rest[rest.indexOf(n) + 1];
if (cmd === "serve") {
  ${serveExits ? 'console.error("port in use"); process.exit(3);' : ""}
  require("node:https").createServer({ key: ${JSON.stringify(cert.key)}, cert: ${JSON.stringify(cert.cert)} }, (q, r) => r.end("{}")).listen(Number(arg("--port")), "127.0.0.1");
} else if (cmd === "pair") {
  console.log("noise");
  console.log(JSON.stringify({ token: "t", device: "d_1", fingerprint: ${JSON.stringify(cert.fingerprint)}, port: Number(arg("--port")), name: arg("--name") }));
}
`);
  chmodSync(file, 0o755);
  return file;
}

async function setup(serveExits = false) {
  const dir = mkdtempSync(path.join(tmpdir(), "basalt-local-"));
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }));
  const port = await freePort();
  const env = { BASALT_MANAGER_BIN: fakeBinary(dir, serveExits), BASALT_MANAGER_ARGS: `--data-dir ${dir} --port ${port}` };
  const local = new LocalManager({ resources: dir, env });
  cleanup.push(() => local.stop());
  return { local, port };
}

describe.skipIf(process.platform === "win32")("LocalManager", () => {
  it("starts the Manager, waits for hello and stops only what it started", async () => {
    const { local, port } = await setup();
    expect(await local.running()).toBe(false);
    await local.ensureRunning();
    expect(await local.running()).toBe(true);
    expect(local.port).toBe(port);
    local.stop();
    await expect.poll(() => local.running(), { timeout: 10000 }).toBe(false);
  });

  it("leaves a Manager that is already running alone", async () => {
    const { local, port } = await setup();
    const server = https.createServer({ key: cert.key, cert: cert.cert }, (_q, r) => r.end("{}"));
    await new Promise<void>((r) => server.listen(port, "127.0.0.1", r));
    cleanup.push(() => { server.closeAllConnections(); server.close(); });
    await local.ensureRunning();
    local.stop();
    expect(await local.running()).toBe(true);
  });

  it("reports a Manager that exits on start", async () => {
    const { local } = await setup(true);
    await expect(local.ensureRunning()).rejects.toThrow(/exit 3\)\. port in use/);
  });

  it("pairs through `pair --direct` with the extra args", async () => {
    const { local, port } = await setup();
    expect(await local.pair("box")).toEqual({ token: "t", device: "d_1", fingerprint: cert.fingerprint, port, name: "box" });
  });
});
