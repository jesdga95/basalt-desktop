// The Basalt binaries this app carries: the installer bundles the agent and the Manager for every OS it supports, so
// nothing is downloaded and nothing depends on a release.
import { existsSync } from "node:fs";
import path from "node:path";

export type Kind = "agent" | "manager";

const ENV = { agent: "BASALT_AGENT_BIN", manager: "BASALT_MANAGER_BIN" } as const;

/** The platform's name in the bundle: `windows-x64`, `linux-x64`, `macos-arm64`, `macos-x64`. */
export function platformName(): { os: string; arch: string } {
  const osName = { win32: "windows", darwin: "macos", linux: "linux" }[process.platform as string];
  if (!osName) throw new Error(`Basalt does not support ${process.platform}.`);
  return { os: osName, arch: process.arch };
}

/**
 * The local path of a binary for a platform: the environment's override (a build for this platform, for development
 * and the smoke tests), else the copy bundled in `resources/bin/<os>-<arch>/`.
 */
export function binaryPath(kind: Kind, env: NodeJS.ProcessEnv, resources: string, osName: string, arch: string): string {
  const over = env[ENV[kind]];
  if (over) {
    const here = platformName();
    if (here.os !== osName || here.arch !== arch) throw new Error(`${ENV[kind]} is a ${here.os}-${here.arch} build; this needs ${osName}-${arch}.`);
    return over;
  }
  const file = path.join(resources, "bin", `${osName}-${arch}`, `basalt-${kind}${osName === "windows" ? ".exe" : ""}`);
  if (!existsSync(file)) throw new Error(`This copy of Basalt does not include basalt-${kind} for ${osName}-${arch} (${file}).`);
  return file;
}
