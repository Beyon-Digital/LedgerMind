import { createRequire } from "node:module";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";

import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

/**
 * Vitest configuration for @finops/web.
 *
 * Component tests (task 5.4) run in a jsdom environment with the React plugin.
 * The setup file registers jest-dom matchers and per-test cleanup, and the `@`
 * alias mirrors the `tsconfig.json` path mapping so test modules resolve
 * `@/lib/...` imports exactly as the app does. The scaffold ships this config so
 * the `test` script completes with a zero exit code on a clean checkout
 * (Requirement 2.1), passing when no test files exist yet.
 */
const packageRequire = createRequire(import.meta.url);

export default defineConfig({
  plugins: [react()],
  resolve: {
    // Native intentionally uses React 19. The web renderer and all shared
    // packages must resolve this app's React 18 instance after npm hoisting.
    dedupe: ["react", "react-dom"],
    alias: {
      "@finops/ui/aiux": fileURLToPath(
        new URL("../../packages/ui/src/aiux/index.ts", import.meta.url),
      ),
      "@finops/ui/primitives": fileURLToPath(
        new URL("../../packages/ui/src/primitives/index.ts", import.meta.url),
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
  test: {
    // Transform the hoisted package so its React imports honor the web
    // aliases instead of Node resolving the native React at workspace root.
    server: {
      deps: { inline: ["@tanstack/react-query", "@tanstack/react-table", "react-markdown"] },
    },
    environment: "jsdom",
    // Node 25+ defines its own `localStorage` global, which shadows jsdom's and
    // is undefined without --localstorage-file. Older Node rejects the flag.
    poolOptions: {
      forks: { execArgv: Number(process.versions.node.split(".")[0]) >= 25 ? ["--no-experimental-webstorage"] : [] },
    },
    globals: true,
    setupFiles: ["./vitest.setup.ts"],
    // HC11-B: the legacy `{app,components,lib}` trees are deleted; the suite
    // covers only the canonical Vite surface.
    include: ["src/**/*.{test,spec}.{ts,tsx}"],
  },
});
