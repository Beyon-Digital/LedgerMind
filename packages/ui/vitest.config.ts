import { createRequire } from "node:module";
import { dirname } from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

/**
 * Vitest configuration for the @finops/ui package.
 *
 * Uses the jsdom environment so React Testing Library can render components
 * into a DOM, and the React plugin so JSX/TSX is transformed. The setup file
 * registers jest-dom matchers and per-test cleanup. Kept intentionally small
 * and additive so sibling test tasks can share the same toolchain.
 */
const packageRequire = createRequire(import.meta.url);

export default defineConfig({
  plugins: [react()],
  resolve: {
    dedupe: ["react", "react-dom"],
    alias: {
      react: dirname(packageRequire.resolve("react/package.json")),
      "react-dom": dirname(packageRequire.resolve("react-dom/package.json")),
    },
  },
  test: {
    // Root React 19 belongs to native. Transform hoisted web renderers so
    // every hook and JSX element uses this package's React 18 instance.
    server: { deps: { inline: ["@tanstack/react-table", "react-markdown"] } },
    environment: "jsdom",
    globals: true,
    setupFiles: ["./vitest.setup.ts"],
    include: ["src/**/*.{test,spec}.{ts,tsx}"],
  },
});
