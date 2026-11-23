import { createRequire } from "node:module";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";

import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

const packageRequire = createRequire(import.meta.url);

export default defineConfig({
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
  test: {
    // Hoisted packages must be transformed so their React imports hit the aliases above
    // instead of Node resolving the workspace-root React 18.
    server: {
      deps: {
        inline: [/@astryxdesign\//, /@testing-library\//, /@tanstack\//, /lucide-react/],
      },
    },
    environment: "jsdom",
    // Node 25+ defines its own `localStorage` global, which shadows jsdom's and
    // is undefined without --localstorage-file. Older Node rejects the flag.
    poolOptions: {
      forks: {
        execArgv: Number(process.versions.node.split(".")[0]) >= 25 ? ["--no-experimental-webstorage"] : [],
      },
    },
    globals: true,
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.{test,spec}.{ts,tsx}"],
    css: false,
  },
});
