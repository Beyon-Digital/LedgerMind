import { createRequire } from "node:module";
import { dirname } from "node:path";
import { fileURLToPath, URL } from "node:url";

import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const packageRequire = createRequire(import.meta.url);

export default defineConfig({
  cacheDir: fileURLToPath(new URL("../../out/vite-cache", import.meta.url)),
  plugins: [react(), tailwindcss()],
  resolve: {
    // Native intentionally uses React 19. The web renderer and all shared
    // packages must resolve this app's React 18 instance after npm hoisting.
    dedupe: ["react", "react-dom"],
    alias: {
      "@finops/ui/aiux": fileURLToPath(
        new URL("../../packages/ui/src/aiux/index.ts", import.meta.url),
      ),
      // Keep an isolated checkout on its own shared sources even when it
      // reuses the main checkout's installed dependency cache.
      "@finops/ui/styles.css": fileURLToPath(
        new URL("../../packages/ui/src/styles.css", import.meta.url),
      ),
      "@finops/ui/tailwind.css": fileURLToPath(
        new URL("../../packages/ui/src/tailwind.css", import.meta.url),
      ),
      "@finops/ui/primitives": fileURLToPath(
        new URL("../../packages/ui/src/primitives/index.ts", import.meta.url),
      ),
      "@finops/design-tokens/spec.css": fileURLToPath(
        new URL("../../packages/design-tokens/spec.css", import.meta.url),
      ),
      "@finops/design-tokens/styles.css": fileURLToPath(
        new URL("../../packages/design-tokens/styles.css", import.meta.url),
      ),
      "@finops/ui": fileURLToPath(new URL("../../packages/ui/src/index.ts", import.meta.url)),
      "@finops/icons": fileURLToPath(new URL("../../packages/icons/src/index.ts", import.meta.url)),
      "@finops/api-client": fileURLToPath(
        new URL("../../packages/api-client/src/index.ts", import.meta.url),
      ),
      "@finops/design-tokens": fileURLToPath(
        new URL("../../packages/design-tokens/src/index.ts", import.meta.url),
      ),
      "@": fileURLToPath(new URL("./src", import.meta.url)),
      react: dirname(packageRequire.resolve("react/package.json")),
      "react-dom": dirname(packageRequire.resolve("react-dom/package.json")),
    },
  },
  server: {
    port: 3000,
    host: true,
  },
  preview: {
    port: 3000,
    host: true,
  },
  build: {
    sourcemap: true,
  },
});
