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
    alias: {
      "@": fileURLToPath(new URL("./", import.meta.url)),
    },
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./vitest.setup.ts"],
    // Keep the established contract tests in the legacy source roots while
    // exercising the new Vite foundation explicitly. The failed migration
    // worker left copied Next tests under src; those are not part of the Vite
    // entrypoint and would make the suite resolve stale aliases.
    include: [
      "{app,components,lib}/**/*.{test,spec}.{ts,tsx}",
      "src/**/*.{test,spec}.{ts,tsx}",
    ],
  },
});
