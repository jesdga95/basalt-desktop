import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { AgentProcess } from "../src/main/agent";
import { binaryPath, platformName } from "../src/main/binaries";

const cleanup: (() => void)[] = [];
afterEach(() => { while (cleanup.length) cleanup.pop()!(); });

// A stand-in for basalt-agent: prints its one line, answers requests with their bearer token and body, streams events.
function fakeAgent(dir: string): string {
  const file = path.join(dir, "basalt-agent");
  writeFileSync(file, `#!${process.execPath}
const http = require("node:http"), fs = require("node:fs"), path = require("node:path");
const args = process.argv.slice(2);
const data = args[args.indexOf("--data-dir") + 1];
fs.mkdirSync(data, { recursive: true });
fs.writeFileSync(path.join(data, "agent.token"), "secret\\n");
const s = http.createServer((q, r) => {
  if (q.url === "/a/v1/events") { r.setHeader("content-type", "text/event-stream"); r.write('data: {"type":"folders"}\\n\\n'); return; }
  let b = ""; q.on("data", (d) => (b += d)); q.on("end", () => {
    if (q.url === "/a/v1/boom") { r.statusCode = 409; r.end('{"error":"already running"}'); return; }
    r.end(JSON.stringify({ auth: q.headers.authorization, method: q.method, body: b ? JSON.parse(b) : null, args }));
  });
});
s.listen(0, "127.0.0.1", () => console.log(JSON.stringify({ agent_port: s.address().port, token_file: path.join(data, "agent.token") })));
process.stdin.resume(); process.stdin.on("end", () => process.exit(0));
`);
  chmodSync(file, 0o755);
  return file;
}

function setup() {
  const dir = mkdtempSync(path.join(tmpdir(), "basalt-agent-"));
  const agent = new AgentProcess({ userData: dir, resources: dir, env: { BASALT_AGENT_BIN: fakeAgent(dir) }, hostname: "box" });
  cleanup.push(() => agent.stop(), () => rmSync(dir, { recursive: true, force: true }));
  return { agent, dir };
}

describe.skipIf(process.platform === "win32")("AgentProcess", () => {
  it("starts the agent on a port the agent chose and presents its token", async () => {
    const { agent, dir } = setup();
    const r = (await agent.request("POST", "/a/v1/x", { a: 1 })) as { auth: string; method: string; body: unknown; args: string[] };
    expect(r.auth).toBe("Bearer secret");
    expect(r.method).toBe("POST");
    expect(r.body).toEqual({ a: 1 });
    expect(r.args).toEqual(["--data-dir", path.join(dir, "agent"), "--chats-dir", path.join(dir, "chats"), "--name", "box", "--stop-with-stdin"]);
  });

  it("answers the agent's error text", async () => {
    const { agent } = setup();
    await expect(agent.request("POST", "/a/v1/boom")).rejects.toThrow("already running");
  });

  it("passes its events on, and stops the process with the app", async () => {
    const { agent } = setup();
    const got: unknown[] = [];
    const off = agent.subscribe((e) => got.push(e));
    await expect.poll(() => got).toEqual([{ type: "folders" }]);
    off();
    agent.stop();
  });
});

describe("the bundled binaries", () => {
  it("come from the installer's bin folder unless the environment names a build", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "basalt-bin-"));
    cleanup.push(() => rmSync(dir, { recursive: true, force: true }));
    const { os: o, arch } = platformName();
    expect(() => binaryPath("agent", {}, dir, o, arch)).toThrow(/does not include basalt-agent/);
    mkdirSync(path.join(dir, "bin", "linux-x64"), { recursive: true });
    writeFileSync(path.join(dir, "bin", "linux-x64", "basalt-manager"), "");
    expect(binaryPath("manager", {}, dir, "linux", "x64")).toBe(path.join(dir, "bin", "linux-x64", "basalt-manager"));
    // the SSH install asks for the remote system's copy, a Windows one by its .exe name
    mkdirSync(path.join(dir, "bin", "windows-x64"), { recursive: true });
    writeFileSync(path.join(dir, "bin", "windows-x64", "basalt-manager.exe"), "");
    expect(binaryPath("manager", {}, dir, "windows", "x64")).toMatch(/basalt-manager\.exe$/);
    expect(binaryPath("agent", { BASALT_AGENT_BIN: "/x/agent" }, dir, o, arch)).toBe("/x/agent");
    expect(() => binaryPath("agent", { BASALT_AGENT_BIN: "/x/agent" }, dir, o === "linux" ? "windows" : "linux", arch)).toThrow(/build; this needs/);
  });
});
