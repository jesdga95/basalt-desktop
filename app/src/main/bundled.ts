// The Manager builds that ship inside the app, one per OS and architecture. The app never downloads a Manager: the SSH
// install copies the box's build from here, and local mode runs this machine's. managers.json lists each file's
// SHA-256, written when the app is packaged by tools/bundle-managers.mjs.
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";

/** The folder holding the builds: BASALT_MANAGERS_DIR (development and tests), else `managers` in the app's resources. */
export function managersDir(env: NodeJS.ProcessEnv): string {
  return env.BASALT_MANAGERS_DIR || path.join((process as NodeJS.Process & { resourcesPath?: string }).resourcesPath ?? "", "managers");
}

export const bundledName = (osName: string, arch: string): string => `basalt-manager-${osName}-${arch}${osName === "windows" ? ".exe" : ""}`;

/** The bundled Manager for a platform, checked against its listed hash. Throws when this app has no such build. */
export function bundledManager(env: NodeJS.ProcessEnv, osName: string, arch: string): string {
  const dir = managersDir(env);
  const name = bundledName(osName, arch);
  const file = path.join(dir, name);
  if (!existsSync(file)) throw new Error(`This copy of Basalt Desktop has no Manager for ${osName} ${arch} (${name} is missing from ${dir}).`);
  let sums: Record<string, string>;
  try {
    sums = JSON.parse(readFileSync(path.join(dir, "managers.json"), "utf8")) as Record<string, string>;
  } catch (e) {
    throw new Error(`The bundled Managers have no readable managers.json in ${dir}: ${(e as Error).message}`);
  }
  const want = sums[name];
  const got = createHash("sha256").update(readFileSync(file)).digest("hex");
  if (!want || want !== got) throw new Error(`The bundled ${name} does not match its checksum: reinstall Basalt Desktop.`);
  return file;
}
