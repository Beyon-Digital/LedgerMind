// The supervising window, built to static files the shell bundles. It shares the
// web app's AI Elements, primitives and tokens from their sources.

import { fileURLToPath, URL } from "node:url";

import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));

export default defineConfig({
  root: here("."),
  // Loaded from the app bundle, so every reference is relative.
  base: "./",
  cacheDir: here("../../../out/vite-cache-agent"),
  plugins: [react(), tailwindcss()],
  resolve: {
    dedupe: ["react", "react-dom"],
    alias: {
      "@finops/ui/ai-elements": here("../../../packages/ui/src/ai-elements/index.ts"),
      "@finops/ui/primitives": here("../../../packages/ui/src/primitives/index.ts"),
      "@finops/ui/icons": here("../../../packages/ui/src/icons.tsx"),
      "@finops/ui/tailwind.css": here("../../../packages/ui/src/tailwind.css"),
      "@finops/design-tokens/spec.css": here("../../../packages/design-tokens/spec.css"),
      "@finops/design-tokens": here("../../../packages/design-tokens/src/index.ts"),
      "@finops/icons": here("../../../packages/icons/src/index.ts"),
    },
  },
  build: {
    outDir: here("../src-tauri/ui/agent"),
    emptyOutDir: true,
    // The window's policy allows no data: fonts, so every asset stays a file.
    assetsInlineLimit: 0,
    target: ["safari17", "chrome120"],
    // The shell's two bundled windows.
    rollupOptions: { input: [here("./index.html"), here("./workspaces.html")] },
  },
  test: {
    environment: "jsdom",
    setupFiles: [here("./test-setup.ts")],
    include: ["*.test.tsx"],
  },
} as Parameters<typeof defineConfig>[0]);
