// Install the Manager over SSH with the system ssh and scp and the user's own keys, and tunnel to it.
import { execFile, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import type { InstallProgress } from "../shared/api";
import { PLAN, STEP } from "../shared/steps";

export interface SshTarget {
  target: string;
  /** Extra ssh arguments, such as `-p 2222` or `-o UserKnownHostsFile=...`. */
  args: string[];
}

export interface PairedBySsh {
  token: string;
  device: string;
  fingerprint: string;
  port: number;
  name: string;
}

export interface RemoteSystem {
  os: "linux" | "windows";
  arch: "x64" | "arm64";
}

export interface InstallOptions extends SshTarget {
  /** The device name to pair as. */
  name: string;
  /** The local path of the Manager binary for the remote system. */
  binary(system: RemoteSystem): Promise<string>;
  onProgress(p: InstallProgress): void;
}

const LINUX_DIR = ".local/share/basalt-manager/bin";
const LINUX_BIN = `${LINUX_DIR}/basalt-manager`;
const UNIT = `[Unit]
Description=Basalt Manager
After=network-online.target

[Service]
ExecStart=%h/.local/share/basalt-manager/bin/basalt-manager serve
Restart=on-failure

[Install]
WantedBy=default.target
`;

interface Output {
  stdout: string;
  stderr: string;
}

function run(file: string, args: string[]): Promise<Output> {
  return new Promise((resolve, reject) => {
    execFile(file, args, { windowsHide: true, maxBuffer: 8 << 20 }, (err, stdout, stderr) => {
      if (err) reject(new Error(`${file} failed: ${(String(stderr) || err.message).trim()}`));
      else resolve({ stdout: String(stdout), stderr: String(stderr) });
    });
  });
}

/** Quote for a POSIX shell. */
export function shq(s: string): string {
  return `'${s.replace(/'/g, `'\\''`)}'`;
}

/** Quote for a PowerShell single-quoted string. */
function psq(s: string): string {
  return `'${s.replace(/'/g, "''")}'`;
}

const sshBase = (t: SshTarget): string[] => ["-o", "BatchMode=yes", ...t.args];

/** scp takes the port as -P where ssh takes -p; everything else is shared. */
function scpArgs(args: string[]): string[] {
  return args.map((a) => (a === "-p" ? "-P" : a));
}

/** Run a POSIX sh script on the remote, whatever the login shell is. */
function sh(t: SshTarget, script: string): Promise<Output> {
  return run("ssh", [...sshBase(t), t.target, `sh -c ${shq(script)}`]);
}

/** Run a PowerShell script on the remote, whether its default shell is cmd or PowerShell. */
function powershell(t: SshTarget, script: string): Promise<Output> {
  const encoded = Buffer.from(script, "utf16le").toString("base64");
  return run("ssh", [...sshBase(t), t.target, `powershell -NoProfile -NonInteractive -EncodedCommand ${encoded}`]);
}

async function upload(t: SshTarget, local: string, remote: string): Promise<void> {
  await run("scp", ["-o", "BatchMode=yes", ...scpArgs(t.args), local, `${t.target}:${remote}`]);
}

export async function detectSystem(t: SshTarget): Promise<RemoteSystem> {
  let unix: Output | null = null;
  let unixError = "";
  try {
    unix = await sh(t, "uname -sm");
  } catch (e) {
    unixError = (e as Error).message;
  }
  if (unix) {
    const [kernel = "", machine = ""] = unix.stdout.trim().split(/\s+/);
    if (kernel !== "Linux") throw new Error(`The Manager supports Linux and Windows machines; ${t.target} reports ${kernel}.`);
    return { os: "linux", arch: archOf(machine) };
  }
  try {
    const win = (await powershell(t, "[Environment]::OSVersion.Platform; $env:PROCESSOR_ARCHITECTURE")).stdout.trim().split(/\s+/);
    if (win[0] !== "Win32NT") throw new Error(`unexpected platform ${win[0]}`);
    return { os: "windows", arch: archOf(win[1] ?? "") };
  } catch (e) {
    throw new Error(`Could not tell what ${t.target} runs. Check that \`ssh ${[...t.args, t.target].join(" ")}\` logs in without a password prompt. (${unixError}; ${(e as Error).message})`);
  }
}

function archOf(machine: string): "x64" | "arm64" {
  const m = machine.toLowerCase();
  if (m === "x86_64" || m === "amd64") return "x64";
  if (m === "aarch64" || m === "arm64") return "arm64";
  throw new Error(`The Manager has no build for the ${machine} processor.`);
}

/** Parse the one JSON line `basalt-manager pair --direct` prints. */
export function parsePairOutput(stdout: string): PairedBySsh {
  const line = stdout.trim().split(/\r?\n/).at(-1) ?? "";
  try {
    return JSON.parse(line) as PairedBySsh;
  } catch {
    throw new Error(`basalt-manager pair printed something unexpected: ${line.slice(0, 200)}`);
  }
}

async function pairWithRetry(attempt: () => Promise<Output>, tries = 10, delayMs = 1000): Promise<PairedBySsh> {
  let last: Error = new Error("not tried");
  for (let i = 0; i < tries; i++) {
    try {
      return parsePairOutput((await attempt()).stdout);
    } catch (e) {
      last = e as Error;
      await new Promise((r) => setTimeout(r, delayMs));
    }
  }
  throw new Error(`The Manager was installed but did not answer a pairing request: ${last.message}`);
}

/** Install the Manager on the remote machine, start it, and pair with it inside the SSH session. */
export async function installOverSsh(o: InstallOptions, pairDelayMs = 1000): Promise<PairedBySsh & RemoteSystem> {
  const step = async <T>(name: string, fn: () => Promise<T>, show: (r: T) => string = () => "", plan?: (r: T) => string[]): Promise<T> => {
    o.onProgress({ step: name, output: "", done: false });
    const r = await fn();
    o.onProgress({ step: name, output: show(r), done: true, ...(plan ? { plan: plan(r) } : {}) });
    return r;
  };
  const system = await step(STEP.detect, () => detectSystem(o), (s) => `${s.os} ${s.arch}`, (s) => PLAN[s.os]);
  const binary = await step(STEP.find, () => o.binary(system));
  const paired = system.os === "linux" ? await installLinux(o, binary, step, pairDelayMs) : await installWindows(o, binary, step, pairDelayMs);
  return { ...paired, ...system };
}

type Step = <T>(name: string, fn: () => Promise<T>, show?: (r: T) => string) => Promise<T>;
const sha256 = (file: string): string => createHash("sha256").update(readFileSync(file)).digest("hex");
const out = (r: Output): string => (r.stdout + r.stderr).trim();

async function installLinux(o: InstallOptions, binary: string, step: Step, pairDelayMs: number): Promise<PairedBySsh> {
  // scp may start in a different folder than the shell's home, so the upload names the folder in full.
  const dir = (await step(STEP.folders, () => sh(o, `mkdir -p ~/${LINUX_DIR} ~/.config/systemd/user && cd ~/${LINUX_DIR} && pwd`), out)).stdout.trim();
  if (!dir.startsWith("/")) throw new Error(`The remote machine did not report its install folder (${dir || "nothing"}).`);
  await step(STEP.upload, () => upload(o, binary, `${dir}/basalt-manager.new`));
  await step(STEP.check, async () => {
    const want = sha256(binary);
    const got = (await sh(o, `sha256sum ~/${LINUX_BIN}.new`)).stdout.trim().split(/\s+/)[0];
    if (got !== want) throw new Error(`The upload to ${o.target} arrived damaged (checksum ${got} instead of ${want}).`);
    return "checksum matches";
  }, (s) => s);
  await step(STEP.install, () => sh(o, `chmod 755 ~/${LINUX_BIN}.new && mv -f ~/${LINUX_BIN}.new ~/${LINUX_BIN}`), out);
  await step(
    STEP.service,
    () =>
      sh(
        o,
        `cat > ~/.config/systemd/user/basalt-manager.service <<'EOF'\n${UNIT}EOF\n` +
          `export XDG_RUNTIME_DIR="\${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"\n` +
          `systemctl --user daemon-reload && systemctl --user enable basalt-manager && systemctl --user restart basalt-manager`,
      ),
    out,
  );
  await step(
    STEP.linger,
    async () => {
      try {
        await sh(o, 'loginctl enable-linger "$USER"');
        return "enabled";
      } catch (e) {
        return `Not enabled (${(e as Error).message}). The Manager stops when you log out of that machine; run \`sudo loginctl enable-linger <user>\` there to keep it running.`;
      }
    },
    (s) => s,
  );
  return step(STEP.pair, () => pairWithRetry(() => sh(o, `~/${LINUX_BIN} pair --direct --name ${shq(o.name)}`), 10, pairDelayMs), (p) => `device ${p.device}`);
}

async function installWindows(o: InstallOptions, binary: string, step: Step, pairDelayMs: number): Promise<PairedBySsh> {
  const dir = (await step(STEP.folders, () => powershell(o, "$d = Join-Path $env:LOCALAPPDATA 'Basalt\\Manager'; New-Item -ItemType Directory -Force $d | Out-Null; $d"), out)).stdout.trim();
  if (!dir) throw new Error("The remote machine did not report its LOCALAPPDATA folder.");
  // The task does not exist on a first install, so a failed stop is expected and only shown.
  await step(STEP.stop, () => powershell(o, "schtasks --% /End /TN \"Basalt Manager\"").catch(() => ({ stdout: "", stderr: "" })), out);
  await step(STEP.upload, () => upload(o, binary, `/${dir.replace(/\\/g, "/")}/basalt-manager.exe`));
  await step(STEP.check, async () => {
    const want = sha256(binary);
    const got = (await powershell(o, "(Get-FileHash -Algorithm SHA256 (Join-Path $env:LOCALAPPDATA 'Basalt\\Manager\\basalt-manager.exe')).Hash")).stdout.trim().toLowerCase();
    if (got !== want) throw new Error(`The upload to ${o.target} arrived damaged (checksum ${got} instead of ${want}).`);
    return "checksum matches";
  }, (s) => s);
  await step(
    STEP.task,
    () =>
      powershell(
        o,
        'schtasks --% /Create /SC ONLOGON /TN "Basalt Manager" /TR "\\"%LOCALAPPDATA%\\Basalt\\Manager\\basalt-manager.exe\\" serve" /F; ' +
          'schtasks --% /Run /TN "Basalt Manager"',
      ),
    out,
  );
  const pairScript = `& (Join-Path $env:LOCALAPPDATA 'Basalt\\Manager\\basalt-manager.exe') pair --direct --name ${psq(o.name)}`;
  return step(STEP.pair, () => pairWithRetry(() => powershell(o, pairScript), 10, pairDelayMs), (p) => `device ${p.device}`);
}

/** An unused local TCP port. */
function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const s = net.createServer();
    s.once("error", reject);
    s.listen(0, "127.0.0.1", () => {
      const port = (s.address() as net.AddressInfo).port;
      s.close(() => resolve(port));
    });
  });
}

function accepts(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const c = net.connect(port, "127.0.0.1");
    c.once("connect", () => { c.destroy(); resolve(true); });
    c.once("error", () => resolve(false));
  });
}

export interface Tunnel {
  port: number;
  /** False once the ssh process has ended. */
  isOpen(): boolean;
  close(): void;
}

/** Forward a free local port to the Manager's port on the remote machine; resolves when the local port accepts. */
export async function openTunnel(t: SshTarget, remotePort: number, timeoutMs = 20000): Promise<Tunnel> {
  const port = await freePort();
  const child = spawn(
    "ssh",
    ["-N", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", ...sshBase(t), "-L", `127.0.0.1:${port}:127.0.0.1:${remotePort}`, t.target],
    { stdio: ["ignore", "ignore", "pipe"], windowsHide: true },
  );
  let stderr = "";
  let exited = false;
  child.stderr?.on("data", (d: Buffer) => { stderr = (stderr + d).slice(-2000); });
  child.once("exit", () => { exited = true; });
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (exited) throw new Error(`The SSH tunnel to ${t.target} closed: ${stderr.trim() || "no message"}. Check that the machine is reachable and your key is loaded.`);
    if (await accepts(port)) return { port, isOpen: () => !exited, close: () => { child.kill(); } };
    await new Promise((r) => setTimeout(r, 100));
  }
  child.kill();
  throw new Error(`The SSH tunnel to ${t.target} did not open within ${timeoutMs / 1000} seconds. ${stderr.trim()}`.trim());
}

/** The concrete `Host` entries of an ssh config file (no wildcards or negations). */
export function listSshHosts(configPath: string = path.join(os.homedir(), ".ssh", "config")): string[] {
  let text: string;
  try {
    text = readFileSync(configPath, "utf8");
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code === "ENOENT") return [];
    throw e;
  }
  const hosts = new Set<string>();
  for (const m of text.matchAll(/^\s*Host\s+(.+?)\s*$/gim)) {
    for (const h of m[1]!.split(/\s+/)) if (!/[*?!]/.test(h)) hosts.add(h);
  }
  return [...hosts];
}
