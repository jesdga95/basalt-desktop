import net from "node:net";
import { EventEmitter } from "node:events";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeEach, describe, expect, it, vi } from "vitest";

const calls: { file: string; args: string[] }[] = [];
let handler: (file: string, args: string[]) => { stdout?: string; error?: string };
const spawned: { args: string[]; child: EventEmitter & { kill: () => void; stderr: EventEmitter } }[] = [];

vi.mock("node:child_process", () => ({
  execFile: (file: string, args: string[], _o: unknown, cb: (e: Error | null, so: string, se: string) => void) => {
    calls.push({ file, args });
    const r = handler(file, args);
    if (r.error) cb(new Error(r.error), "", r.error);
    else cb(null, r.stdout ?? "", "");
  },
  spawn: (_file: string, args: string[]) => {
    const child = Object.assign(new EventEmitter(), { kill: vi.fn(), stderr: new EventEmitter() });
    spawned.push({ args, child });
    return child;
  },
}));

const { installOverSsh, openTunnel, listSshHosts, shq } = await import("../src/main/ssh");
const { PLAN } = await import("../src/shared/steps");

const pairJson = JSON.stringify({ token: "t", device: "d_1", fingerprint: "ab".repeat(32), port: 7443, name: "forge" });
const decode = (cmd: string) => Buffer.from(cmd.split("-EncodedCommand ")[1]!, "base64").toString("utf16le");
const remoteCmd = (c: { args: string[] }) => c.args.at(-1)!;

const dir = mkdtempSync(path.join(tmpdir(), "basalt-ssh-"));
const bin = path.join(dir, "basalt-manager");
writeFileSync(bin, "a manager build");
const binSum = createHash("sha256").update("a manager build").digest("hex");
afterAll(() => rmSync(dir, { recursive: true, force: true }));
beforeEach(() => { calls.length = 0; spawned.length = 0; });

describe("install over ssh: Linux", () => {
  const progress: { step: string; output: string; done: boolean }[] = [];
  const opts = {
    target: "me@box", args: ["-p", "2222", "-o", "UserKnownHostsFile=/tmp/kh"], name: "laptop",
    binary: async () => bin, onProgress: (p: { step: string; output: string; done: boolean }) => progress.push(p),
  };

  it("runs the exact steps and reports a refused linger without failing", async () => {
    progress.length = 0;
    let pairTries = 0;
    handler = (_file, args) => {
      const cmd = args.at(-1)!;
      if (cmd === "sh -c 'uname -sm'") return { stdout: "Linux x86_64\n" };
      if (cmd.includes("enable-linger")) return { error: "Access denied" };
      if (cmd.includes(" pair --direct")) return ++pairTries < 3 ? { error: "connection refused" } : { stdout: `warming up\n${pairJson}\n` };
      if (cmd.includes("sha256sum")) return { stdout: `${binSum}  /home/me/x\n` };
      if (cmd.includes("mkdir -p")) return { stdout: "/home/me/.local/share/basalt-manager/bin\n" };
      return { stdout: "" };
    };
    const r = await installOverSsh(opts, 1);
    expect(r).toMatchObject({ token: "t", device: "d_1", os: "linux", arch: "x64" });
    expect(pairTries).toBe(3);

    const base = ["-o", "BatchMode=yes", "-p", "2222", "-o", "UserKnownHostsFile=/tmp/kh", "me@box"];
    expect(calls[0]).toEqual({ file: "ssh", args: [...base, "sh -c 'uname -sm'"] });
    expect(remoteCmd(calls[1]!)).toBe("sh -c 'mkdir -p ~/.local/share/basalt-manager/bin ~/.config/systemd/user && cd ~/.local/share/basalt-manager/bin && pwd'");
    expect(calls[2]).toEqual({ file: "scp", args: ["-o", "BatchMode=yes", "-P", "2222", "-o", "UserKnownHostsFile=/tmp/kh", bin, "me@box:/home/me/.local/share/basalt-manager/bin/basalt-manager.new"] });
    expect(remoteCmd(calls[3]!)).toContain("sha256sum");
    expect(remoteCmd(calls[4]!)).toContain("chmod 755 ~/.local/share/basalt-manager/bin/basalt-manager.new && mv -f");
    const unit = remoteCmd(calls[5]!);
    expect(unit).toContain("ExecStart=%h/.local/share/basalt-manager/bin/basalt-manager serve");
    expect(unit).toContain("Restart=on-failure");
    expect(unit).toContain("systemctl --user daemon-reload && systemctl --user enable basalt-manager && systemctl --user restart basalt-manager");
    expect(remoteCmd(calls[6]!)).toBe(`sh -c ${shq('loginctl enable-linger "$USER"')}`);
    expect(remoteCmd(calls[7]!)).toBe("sh -c '~/.local/share/basalt-manager/bin/basalt-manager pair --direct --name '\\''laptop'\\'''");
    expect(progress.find((p) => p.step === "Keep it running after logout" && p.output)?.output).toMatch(/Not enabled.*sudo loginctl enable-linger/);
  });

  it("refuses a macOS machine", async () => {
    handler = () => ({ stdout: "Darwin arm64\n" });
    await expect(installOverSsh(opts, 1)).rejects.toThrow(/Linux and Windows.*Darwin/);
  });

  it("explains an unreachable machine", async () => {
    handler = () => ({ error: "Permission denied (publickey)" });
    await expect(installOverSsh(opts, 1)).rejects.toThrow(/logs in without a password prompt/);
  });
});

describe("install over ssh: Windows", () => {
  it("detects through PowerShell, installs a logon task and pairs", async () => {
    handler = (_f, args) => {
      const cmd = args.at(-1)!;
      if (cmd.startsWith("sh -c")) return { error: "'sh' is not recognized" };
      if (cmd.startsWith("powershell")) {
        const script = decode(cmd);
        if (script.includes("OSVersion")) return { stdout: "Win32NT\r\nAMD64\r\n" };
        if (script.includes("New-Item")) return { stdout: "C:\\Users\\me\\AppData\\Local\\Basalt\\Manager\r\n" };
        if (script.includes("Get-FileHash")) return { stdout: `${binSum.toUpperCase()}\r\n` };
        if (script.includes("pair --direct")) return { stdout: `${pairJson}\r\n` };
      }
      return { stdout: "" };
    };
    const r = await installOverSsh({ target: "me@win", args: [], name: "it's", binary: async () => bin, onProgress: () => {} }, 1);
    expect(r).toMatchObject({ os: "windows", arch: "x64", device: "d_1" });
    const scripts = calls.filter((c) => c.file === "ssh").map((c) => remoteCmd(c)).filter((c) => c.startsWith("powershell")).map(decode);
    expect(scripts.some((s) => s.includes('schtasks --% /Create /SC ONLOGON /TN "Basalt Manager" /TR "\\"%LOCALAPPDATA%\\Basalt\\Manager\\basalt-manager.exe\\" serve" /F'))).toBe(true);
    expect(scripts.some((s) => s.includes('schtasks --% /Run /TN "Basalt Manager"'))).toBe(true);
    expect(scripts.at(-1)).toContain("--name 'it''s'");
    expect(calls.find((c) => c.file === "scp")!.args.at(-1)).toBe("me@win:/C:/Users/me/AppData/Local/Basalt/Manager/basalt-manager.exe");
  });
});

describe("openTunnel", () => {
  it("runs the forward and resolves when the local port accepts", async () => {
    const p = openTunnel({ target: "me@box", args: ["-p", "2222"] }, 7443, 5000);
    await expect.poll(() => spawned.length).toBe(1);
    const args = spawned[0]!.args;
    const forward = args[args.indexOf("-L") + 1]!;
    expect(args).toEqual(["-N", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-o", "BatchMode=yes", "-p", "2222", "-L", forward, "me@box"]);
    const m = /^127\.0\.0\.1:(\d+):127\.0\.0\.1:7443$/.exec(forward)!;
    const server = net.createServer((s) => s.destroy()).listen(Number(m[1]), "127.0.0.1");
    const t = await p;
    expect(t.port).toBe(Number(m[1]));
    t.close();
    expect(spawned[0]!.child.kill).toHaveBeenCalled();
    server.close();
  });

  it("reports an ssh that exits", async () => {
    const p = openTunnel({ target: "me@box", args: [] }, 7443, 5000);
    await expect.poll(() => spawned.length).toBe(1);
    spawned[0]!.child.stderr.emit("data", Buffer.from("Permission denied"));
    spawned[0]!.child.emit("exit", 255);
    await expect(p).rejects.toThrow(/Permission denied/);
  });
});

describe("listSshHosts", () => {
  it("lists concrete hosts only", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "basalt-ssh-"));
    writeFileSync(path.join(dir, "config"), "Host forge\n  HostName 10.0.0.2\nHost *.lab !skip box2 box3\nHost *\n  User me\nhost Forge2\n");
    expect(listSshHosts(path.join(dir, "config"))).toEqual(["forge", "box2", "box3", "Forge2"]);
    expect(listSshHosts(path.join(dir, "missing"))).toEqual([]);
    rmSync(dir, { recursive: true });
  });
});

describe("install over ssh: a damaged upload", () => {
  it("stops before installing when the checksum on the box differs", async () => {
    calls.length = 0;
    handler = (_f, args) => {
      const cmd = args.at(-1)!;
      if (cmd === "sh -c 'uname -sm'") return { stdout: "Linux x86_64\n" };
      if (cmd.includes("mkdir -p")) return { stdout: "/home/me/.local/share/basalt-manager/bin\n" };
      if (cmd.includes("sha256sum")) return { stdout: `${"0".repeat(64)}  x\n` };
      return { stdout: "" };
    };
    await expect(installOverSsh({ target: "me@box", args: [], name: "n", binary: async () => bin, onProgress: () => {} }, 1)).rejects.toThrow(/arrived damaged/);
    expect(calls.some((c) => remoteCmd(c).includes("chmod 755"))).toBe(false);
  });
});

describe("the install's step reports", () => {
  it("name only steps of the plan, start then end each, and carry the plan once the system is known", async () => {
    const reports: { step: string; output: string; done: boolean; plan?: string[] }[] = [];
    handler = (_file, args) => {
      const cmd = args.at(-1)!;
      if (cmd === "sh -c 'uname -sm'") return { stdout: "Linux x86_64\n" };
      if (cmd.includes(" pair --direct")) return { stdout: `${pairJson}\n` };
      if (cmd.includes("sha256sum")) return { stdout: `${binSum}  /home/me/x\n` };
      if (cmd.includes("mkdir -p")) return { stdout: "/home/me/.local/share/basalt-manager/bin\n" };
      return { stdout: "" };
    };
    await installOverSsh({ target: "me@box", args: [], name: "n", binary: async () => bin, onProgress: (p) => reports.push(p) }, 1);
    const plan = reports.find((r) => r.plan)!;
    expect(plan.step).toBe("Detect the system");
    expect(plan.done).toBe(true);
    expect(plan.plan).toEqual(PLAN.linux);
    expect([...new Set(reports.map((r) => r.step))]).toEqual(PLAN.linux);
    for (const name of PLAN.linux) expect(reports.filter((r) => r.step === name).map((r) => r.done)).toEqual([false, true]);
  });
});
