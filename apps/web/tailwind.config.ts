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
    "./src/**/*.{ts,tsx}",
    "./app/**/*.{ts,tsx}",
    "./components/**/*.{ts,tsx}",
    "./lib/**/*.{ts,tsx}",
    "../../packages/ui/src/**/*.{ts,tsx}",
  ],
  theme: {
    extend: {
      // Semantic tokens resolve through CSS custom properties defined in
      // app/globals.css, which also carries the `prefers-color-scheme: dark`
      // overrides — the UI auto-switches light/dark with the OS preference.
      colors: {
        bg: "rgb(var(--color-bg) / <alpha-value>)",
        surface: "rgb(var(--color-surface) / <alpha-value>)",
        ink: "rgb(var(--color-ink) / <alpha-value>)",
        muted: "rgb(var(--color-muted) / <alpha-value>)",
        accent: "rgb(var(--color-accent) / <alpha-value>)",
        border: "rgb(var(--color-border) / <alpha-value>)",
        ok: "rgb(var(--color-ok) / <alpha-value>)",
        danger: "rgb(var(--color-danger) / <alpha-value>)",
        warn: "rgb(var(--color-warn) / <alpha-value>)",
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
