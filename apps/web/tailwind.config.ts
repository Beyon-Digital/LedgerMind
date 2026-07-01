import type { Config } from "tailwindcss";

/**
 * Tailwind configuration for @finops/web.
 *
 * Encodes the Stripe-like Design_Tokens from docs/ui-spec.md (Requirements
 * 2.2, 2.3). The `content` globs include the shared @finops/ui source so the
 * utility classes used by shared components (e.g. the DataTable's `shadow-pop`,
 * `border-border`, `text-ink`) are emitted in the app's stylesheet.
 *
 * Font tokens list the literal family names first (Inter for sans, JetBrains
 * Mono for mono) followed by the next/font CSS variables that self-host the
 * actual webfonts, then system fallbacks.
 */
const config: Config = {
  content: [
    "./app/**/*.{ts,tsx}",
    "./components/**/*.{ts,tsx}",
    "./lib/**/*.{ts,tsx}",
    "../../packages/ui/src/**/*.{ts,tsx}",
  ],
  theme: {
    extend: {
      colors: {
        bg: "#F7F9FC", // app background
        surface: "#FFFFFF", // card surface
        ink: "#1A1F36", // primary text
        muted: "#4F566B", // secondary text
        accent: "#635BFF", // blurple
        border: "#E3E8EE", // 1px borders
        ok: "#00D924",
        danger: "#FF2C3C",
        warn: "#FFB020",
      },
      fontFamily: {
        sans: ["Inter", "var(--font-inter)", "system-ui", "sans-serif"],
        mono: ["JetBrains Mono", "var(--font-jetbrains-mono)", "monospace"],
      },
      boxShadow: {
        pop: "0 2px 5px rgba(0,0,0,0.05)",
      },
    },
  },
  plugins: [],
};

export default config;
