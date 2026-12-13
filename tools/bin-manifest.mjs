// Writes the SHA-256 manifest of the binaries the app carries: every file under app/resources/bin/<os>-<arch>/ gets an
// entry in app/resources/bin/manifest.json, keyed by its path below bin/. The app checks a Manager against it before
// it uploads the Manager over SSH (and the box checks the upload again). Run it when the app is packaged, after the
// binaries are laid out.
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const bin = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "app", "resources", "bin");
const sums = {};
for (const dir of readdirSync(bin, { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => d.name).sort()) {
  for (const file of readdirSync(path.join(bin, dir)).sort()) sums[`${dir}/${file}`] = createHash("sha256").update(readFileSync(path.join(bin, dir, file))).digest("hex");
}
if (!Object.keys(sums).length) throw new Error(`no binaries under ${bin}`);
writeFileSync(path.join(bin, "manifest.json"), `${JSON.stringify(sums, null, 2)}\n`);
console.log(`manifest of ${Object.keys(sums).join(", ")}`);
