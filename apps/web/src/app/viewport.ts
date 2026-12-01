import { useLayoutEffect, useState, useSyncExternalStore, type RefObject } from "react";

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

/** Whether the element is at least `min` pixels wide, kept current as it
 * resizes. Layout that depends on the room a region has, not on the window: the
 * Copilot panel docked beside a page takes room the window width does not show.
 * An element that has not been laid out (zero width) counts as wide, so nothing
 * flashes compact. */
export function useElementWide(ref: RefObject<HTMLElement | null>, min: number): boolean {
  const [wide, setWide] = useState(true);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return undefined;
    const measure = () => setWide(element.clientWidth === 0 || element.clientWidth >= min);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref, min]);
  return wide;
}
