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
export default defineConfig({
  plugins: [react()],
  resolve: {
    // Native intentionally uses React 19. The web renderer and all shared
    // packages must resolve this app's React 18 instance after npm hoisting.
    dedupe: ["react", "react-dom"],
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
      react: fileURLToPath(new URL("./node_modules/react", import.meta.url)),
      "react-dom": fileURLToPath(new URL("./node_modules/react-dom", import.meta.url)),
    },
  },
  test: {
    // Transform the hoisted package so its React imports honor the web
    // aliases instead of Node resolving the native React at workspace root.
    server: { deps: { inline: ["@tanstack/react-query", "react-markdown"] } },
    environment: "jsdom",
    globals: true,
    setupFiles: ["./vitest.setup.ts"],
    // HC11-B: the legacy `{app,components,lib}` trees are deleted; the suite
    // covers only the canonical Vite surface.
    include: ["src/**/*.{test,spec}.{ts,tsx}"],
  },
});
