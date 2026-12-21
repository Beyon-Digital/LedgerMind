import { createRequire } from "node:module";
import { dirname } from "node:path";
import { fileURLToPath, URL } from "node:url";

import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// Resolving React from this file pins every import, including those made by hoisted
// packages, to the one copy this package sees.
const packageRequire = createRequire(import.meta.url);

export default defineConfig({
  // Set ADMIN_BASE_PATH=/platform/ to serve the console under a sub-path.
  base: process.env.ADMIN_BASE_PATH ?? "/",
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
