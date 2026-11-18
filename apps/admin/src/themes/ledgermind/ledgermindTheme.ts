/**
 * LedgerMind admin theme: the one place raw colour, type, size and motion values live.
 * It extends Astryx's neutral theme and overrides tokens only; components stay Astryx.
 *
 * Rebuild after editing: `npm run theme:build -w @finops/admin` (writes the sibling
 * ledgermind.css / ledgermind.js / ledgermind.d.ts that the app loads).
 *
 * Direction (docs: shared DESIGN.md): warm neutrals, one terracotta accent used only for the
 * primary action, selection, links and focus. Success/error/warning/info colours are reserved
 * for status. Every text pair here is at least 4.5:1 and every icon/border-on-control pair
 * at least 3:1 in both modes (checked with scripts/check-contrast.mjs).
 */
import { defineTheme } from "@astryxdesign/core/theme";
import { neutralTheme } from "@astryxdesign/theme-neutral/built";

type Pair = [light: string, dark: string];

/** Warm neutral ramp. */
const bg: Pair = ["#FAF9F7", "#1A1917"];
const surface: Pair = ["#FFFFFF", "#232220"];
const surface2: Pair = ["#F3F1EC", "#2C2B28"];
const border: Pair = ["#E6E3DC", "#3A3835"];
/** Control outlines (inputs, switches) need 3:1 against the surface they sit on. */
const borderControl: Pair = ["#8F897D", "#7A766E"];
const text: Pair = ["#1F1E1B", "#F2F0EB"];
const text2: Pair = ["#5E5B54", "#B5B1A8"];
const text3: Pair = ["#6B675F", "#9A968D"];

const accent: Pair = ["#B0502D", "#DE7E56"];
const onAccent: Pair = ["#FFFFFF", "#1A1917"];

/** Status colours: text/icon tone, solid fill, and a quiet background with its text. */
interface Status {
  tone: Pair;
  bg: Pair;
  on: Pair;
}
const success: Status = {
  tone: ["#2A7348", "#6BC48F"],
  bg: ["#E3F0E8", "#22352A"],
  on: ["#1F5A38", "#9ADBB5"],
};
const error: Status = {
  tone: ["#B3261E", "#F0877E"],
  bg: ["#F8E4E2", "#3D2220"],
  on: ["#8F1D17", "#F5A9A2"],
};
const warning: Status = {
  tone: ["#8A5A00", "#E3B24F"],
  bg: ["#F8ECD2", "#3B2F14"],
  on: ["#6B4500", "#EBC272"],
};
const info: Status = {
  tone: ["#2F5F8A", "#8DB6DB"],
  bg: ["#E2EAF2", "#1F2D3B"],
  on: ["#234A6D", "#A9C8E4"],
};

/**
 * Motion: every duration sits in 120-200 ms and every curve is ease-out. Components and the
 * app's own CSS read these tokens, so changing them here retunes both.
 */
const EASE_OUT = "cubic-bezier(0, 0, 0.2, 1)";

const sansFallbacks = 'system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", sans-serif';

export const ledgermindTheme = defineTheme({
  name: "ledgermind",
  extends: neutralTheme,

  // Fonts come from the platform: nothing is fetched from a third party by an admin console.
  typography: {
    scale: { base: 14, ratio: 1.2 },
    body: { family: "ui-sans-serif", fallbacks: sansFallbacks },
    heading: {
      family: "ui-sans-serif",
      fallbacks: sansFallbacks,
      weights: { 3: "semibold", 4: "semibold" },
    },
    code: {
      family: "ui-monospace",
      fallbacks: '"SF Mono", Monaco, Consolas, "Liberation Mono", monospace',
    },
  },

  tokens: {
    // Surfaces
    "--color-background-body": bg,
    "--color-background-surface": surface,
    "--color-background-card": surface,
    "--color-background-popover": surface,
    "--color-background-muted": surface2,
    "--color-skeleton": ["#DDD9D0", "#403E3A"],

    // Text and icons
    "--color-text-primary": text,
    "--color-text-secondary": text2,
    "--color-text-disabled": ["#8F8A80", "#6B675F"],
    "--color-icon-primary": text,
    "--color-icon-secondary": text3,
    "--color-icon-disabled": ["#8F8A80", "#6B675F"],

    // The single accent
    "--color-accent": accent,
    "--color-accent-muted": ["#F3E2DA", "#3A2B24"],
    "--color-text-accent": accent,
    "--color-icon-accent": accent,
    "--color-on-accent": onAccent,

    // Lines
    "--color-border": border,
    "--color-border-emphasized": borderControl,

    // Interaction tints and overlays
    "--color-neutral": ["#1F1E1B0F", "#F2F0EB1A"],
    "--color-overlay": ["#00000066", "#000000A6"],
    "--color-overlay-hover": ["#1F1E1B0D", "#F2F0EB0D"],
    "--color-overlay-pressed": ["#1F1E1B1A", "#F2F0EB1A"],
    "--color-tint-hover": text,
    "--color-shadow": ["#00000014", "#00000066"],

    // Status
    "--color-success": success.tone,
    "--color-success-muted": success.bg,
    "--color-on-success": onAccent,
    "--color-on-success-muted": success.on,
    "--color-text-success": success.tone,
    "--color-error": error.tone,
    "--color-error-muted": error.bg,
    "--color-on-error": onAccent,
    "--color-on-error-muted": error.on,
    "--color-text-error": error.tone,
    "--color-warning": ["#E3A32B", "#E3B24F"],
    "--color-warning-muted": warning.bg,
    "--color-on-warning": "#1F1E1B",
    "--color-on-warning-muted": warning.on,
    "--color-text-warning": warning.tone,
    "--color-info": info.tone,
    "--color-info-muted": info.bg,
    "--color-on-info": onAccent,
    "--color-on-info-muted": info.on,
    "--color-text-info": info.tone,

    // Type: 14px body, 12px captions, headings 24/20/16 at weight 600.
    "--text-supporting-size": "var(--font-size-base)",
    "--text-supporting-leading": "1.4286",
    "--text-heading-3-weight": "var(--font-weight-semibold)",
    "--text-heading-4-weight": "var(--font-weight-semibold)",

    // Shape and size: radius 8 for controls and cards, 12 for dialogs; controls 40px.
    "--radius-inner": "4px",
    "--radius-element": "8px",
    "--radius-container": "12px",
    "--radius-page": "12px",
    "--size-element-sm": "32px",
    "--size-element-md": "40px",
    "--size-element-lg": "44px",

    // Elevation: borders for everything except overlays, which get one soft shadow.
    "--shadow-low": "none",
    "--shadow-med": "0 4px 16px light-dark(rgb(0 0 0 / 0.08), rgb(0 0 0 / 0.4))",
    "--shadow-high": "0 4px 16px light-dark(rgb(0 0 0 / 0.08), rgb(0 0 0 / 0.4))",

    // Focus ring: 2px accent, never removed.
    "--focus-outline-width": "2px",
    "--focus-outline-style": "solid",
    "--focus-outline-color": "var(--color-accent)",
    "--focus-outline-offset": "2px",

    // Motion
    "--duration-fast-min": "120ms",
    "--duration-fast": "150ms",
    "--duration-fast-max": "180ms",
    "--duration-medium-min": "160ms",
    "--duration-medium": "180ms",
    "--duration-medium-max": "200ms",
    "--duration-slow-min": "160ms",
    "--duration-slow": "180ms",
    "--duration-slow-max": "200ms",
    "--duration-exit": "var(--duration-fast)",
    "--ease-standard": EASE_OUT,
    "--ease-entrance": EASE_OUT,
    "--ease-move": EASE_OUT,
    "--ease-exit": EASE_OUT,
  },

  // Status badges are quiet: a tinted background with strong text, never a solid fill.
  components: {
    // Toasts follow the overlay rule: surface fill, 1px border, one soft shadow.
    toast: {
      base: {
        backgroundColor: "var(--color-background-popover)",
        color: "var(--color-text-primary)",
        border: "1px solid var(--color-border-emphasized)",
        boxShadow: "var(--shadow-med)",
      },
      "type:error": {
        backgroundColor: "var(--color-error-muted)",
        color: "var(--color-on-error-muted)",
        border: "1px solid var(--color-error)",
      },
    },
    badge: {
      base: { fontWeight: "500" },
      "variant:success": {
        backgroundColor: "var(--color-success-muted)",
        color: "var(--color-on-success-muted)",
      },
      "variant:error": {
        backgroundColor: "var(--color-error-muted)",
        color: "var(--color-on-error-muted)",
      },
      "variant:warning": {
        backgroundColor: "var(--color-warning-muted)",
        color: "var(--color-on-warning-muted)",
      },
      "variant:info": {
        backgroundColor: "var(--color-info-muted)",
        color: "var(--color-on-info-muted)",
      },
    },
  },

  adaptations: {
    rules: [
      {
        // 44px targets on touch.
        when: { pointer: "coarse" },
        value: {
          tokens: {
            "--size-element-sm": "40px",
            "--size-element-md": "44px",
            "--size-element-lg": "44px",
          },
        },
      },
    ],
  },
});
