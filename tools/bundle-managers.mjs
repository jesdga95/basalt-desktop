// Puts the Manager builds into the app package: copies every basalt-manager-<os>-<arch>[.exe] from a folder (default
// app/manager-bin, where CI downloads them) into app/resources/managers and writes managers.json with their SHA-256.
// The app never downloads a Manager; the SSH install copies the box's build from here.
import { createHash } from "node:crypto";
import { cpSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "app");
const from = path.resolve(process.argv[2] || path.join(root, "manager-bin"));
const to = path.join(root, "resources", "managers");
rmSync(to, { recursive: true, force: true });
mkdirSync(to, { recursive: true });
const sums = {};
for (const name of readdirSync(from).filter((n) => /^basalt-manager-(linux|windows)-(x64|arm64)(\.exe)?$/.test(n)).sort()) {
  cpSync(path.join(from, name), path.join(to, name));
  sums[name] = createHash("sha256").update(readFileSync(path.join(to, name))).digest("hex");
}
if (!Object.keys(sums).length) throw new Error(`no basalt-manager-<os>-<arch> builds in ${from}`);
writeFileSync(path.join(to, "managers.json"), `${JSON.stringify(sums, null, 2)}\n`);
console.log(`bundled ${Object.keys(sums).join(", ")}`);
