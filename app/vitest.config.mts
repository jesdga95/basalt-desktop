import { readFileSync } from "node:fs";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [
    {
      // Matches the esbuild text loader the app bundle uses for the pinned release key.
      name: "pub-as-text",
      transform(_code, id) {
        if (id.endsWith(".pub")) return { code: `export default ${JSON.stringify(readFileSync(id, "utf8"))};`, map: null };
      },
    },
  ],
});
