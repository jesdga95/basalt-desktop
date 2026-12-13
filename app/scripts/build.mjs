// Bundles the main process, the preload script and the renderer into dist/, and copies the static files.
import { build } from "esbuild";
import { cpSync, mkdirSync } from "node:fs";

const watch = process.argv.includes("--watch");
const common = { bundle: true, sourcemap: true, logLevel: "info", target: "es2023" };
mkdirSync("dist", { recursive: true });
await Promise.all([
  build({ ...common, entryPoints: ["src/main/main.ts"], outfile: "dist/main.js", platform: "node", format: "cjs", external: ["electron"] }),
  build({ ...common, entryPoints: ["src/preload/preload.ts"], outfile: "dist/preload.js", platform: "node", format: "cjs", external: ["electron"] }),
  build({ ...common, entryPoints: ["src/renderer/main.ts"], outfile: "dist/renderer.js", platform: "browser", format: "iife" }),
]);
cpSync("static", "dist", { recursive: true });
cpSync("src/renderer/onboarding.css", "dist/onboarding.css");
cpSync("src/renderer/picker.css", "dist/picker.css");
cpSync("src/renderer/contours.svg", "dist/contours.svg");
cpSync("build/icon.svg", "dist/icon.svg");
if (watch) console.log("built");
