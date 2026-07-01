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
export default defineConfig({
  plugins: [react()],
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./vitest.setup.ts"],
    include: ["src/**/*.{test,spec}.{ts,tsx}"],
  },
});
