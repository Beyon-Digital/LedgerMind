import { createRequire } from "node:module";
import { dirname } from "node:path";
import { fileURLToPath, URL } from "node:url";

import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// This package runs React 19 (required by Astryx) while the workspace root, apps/web
// and packages/ui stay on React 18. npm nests React 19 under apps/admin/node_modules
// (the same way apps/mobile does); resolving from this file pins every import, including
// those made by hoisted packages, to that copy.
const packageRequire = createRequire(import.meta.url);

export default defineConfig({
  cacheDir: fileURLToPath(new URL("../../out/vite-cache-admin", import.meta.url)),
  plugins: [react()],
  resolve: {
    dedupe: ["react", "react-dom"],
    alias: {
      "@finops/api-client": fileURLToPath(
        new URL("../../packages/api-client/src/index.ts", import.meta.url),
      ),
      "@": fileURLToPath(new URL("./src", import.meta.url)),
      react: dirname(packageRequire.resolve("react/package.json")),
      "react-dom": dirname(packageRequire.resolve("react-dom/package.json")),
    },
  },
  server: { port: 5200, strictPort: true, host: true },
  preview: { port: 5200, strictPort: true, host: true },
  build: { sourcemap: true },
});
