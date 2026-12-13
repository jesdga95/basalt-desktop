// The Basalt binaries this app carries: the installer bundles the agent, the Manager and Salty's runtime for every OS it
// supports, so nothing is downloaded and nothing depends on a release.
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";

export type Kind = "agent" | "manager" | "salty";

const ENV = { agent: "BASALT_AGENT_BIN", manager: "BASALT_MANAGER_BIN", salty: "BASALT_SALTY_BIN" } as const;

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

/**
 * The Manager to run or to copy to a box: `binaryPath`, and for the bundled copy also checked against the SHA-256 manifest
 * the packaging step wrote (`resources/bin/manifest.json`, see tools/bin-manifest.mjs). The override from the
 * environment is the developer's own build and is not in the manifest.
 */
export function managerPath(env: NodeJS.ProcessEnv, resources: string, osName: string, arch: string): string {
  const file = binaryPath("manager", env, resources, osName, arch);
  if (env[ENV.manager]) return file;
  const key = `${osName}-${arch}/${path.basename(file)}`;
  let sums: Record<string, string>;
  try {
    sums = JSON.parse(readFileSync(path.join(resources, "bin", "manifest.json"), "utf8")) as Record<string, string>;
  } catch (e) {
    throw new Error(`The bundled binaries have no readable manifest.json in ${path.join(resources, "bin")}: ${(e as Error).message}`);
  }
  const got = createHash("sha256").update(readFileSync(file)).digest("hex");
  if (!sums[key] || sums[key] !== got) throw new Error(`The bundled ${key} does not match its checksum: reinstall Basalt Desktop.`);
  return file;
}
