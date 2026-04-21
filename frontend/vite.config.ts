/// <reference types="vitest" />
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import path from "path";
import { dirname } from "path";
import { fileURLToPath } from "url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
  server: {
    port: 3060,
    host: "0.0.0.0",
    allowedHosts: ["jae.local", "localhost"],
    proxy: {
      "/api": {
        target: "http://jae.local:9091",
        changeOrigin: true,
      },
      "/ws": {
        target: "ws://jae.local:9091",
        ws: true,
      },
    },
  },
  build: {
    outDir: "dist",
    sourcemap: true,
  },
  test: {
    globals: true,
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
    include: ["./src/test/**/*.{test,spec}.{ts,tsx}"],
  },
});
