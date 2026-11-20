import { useSyncExternalStore } from "react";

/** The breakpoint set of the shared specification (ADR-0012): 640, 768, 1024, 1280. */
export const BREAKPOINTS = { sm: 640, md: 768, lg: 1024, xl: 1280 } as const;

export type ViewportBand = "base" | "sm" | "md" | "lg" | "xl";

/** The widest breakpoint at or below `width`; `base` is a phone under 640px. */
export function viewportBand(width: number): ViewportBand {
  if (width >= BREAKPOINTS.xl) return "xl";
  if (width >= BREAKPOINTS.lg) return "lg";
  if (width >= BREAKPOINTS.md) return "md";
  if (width >= BREAKPOINTS.sm) return "sm";
  return "base";
}

function subscribe(onChange: () => void): () => void {
  window.addEventListener("resize", onChange);
  return () => window.removeEventListener("resize", onChange);
}

/** Server and first-paint fallback: a desktop width, so nothing flashes compact. */
const SERVER_WIDTH = BREAKPOINTS.xl;

/** The viewport width and its band, updated on resize. */
export function useViewport(): { width: number; band: ViewportBand; compact: boolean } {
  const width = useSyncExternalStore(
    subscribe,
    () => window.innerWidth,
    () => SERVER_WIDTH,
  );
  return { width, band: viewportBand(width), compact: width < BREAKPOINTS.md };
}
