import { useSyncExternalStore } from "react";

/**
 * Breakpoints from the shared design spec: phone < 640, tablet 640-1023, desktop >= 1024.
 * Layout differences are done in CSS wherever possible. These hooks exist only where the
 * component tree itself must differ (bottom tab bar vs sidebar, cards vs table, sheet vs modal).
 */
export type Layout = "phone" | "tablet" | "desktop";

export const PHONE_QUERY = "(max-width: 639px)";
export const TABLET_DOWN_QUERY = "(max-width: 1023px)";
/** Below this width a table cannot show its columns without scrolling sideways. */
export const COMPACT_LIST_QUERY = "(max-width: 767px)";

function subscribeTo(query: string) {
  return (listener: () => void) => {
    const list = window.matchMedia(query);
    list.addEventListener("change", listener);
    return () => list.removeEventListener("change", listener);
  };
}

export function useMediaQuery(query: string): boolean {
  return useSyncExternalStore(
    subscribeTo(query),
    () => window.matchMedia(query).matches,
    () => false,
  );
}

export function useBreakpoint(): Layout {
  const phone = useMediaQuery(PHONE_QUERY);
  const tabletDown = useMediaQuery(TABLET_DOWN_QUERY);
  return phone ? "phone" : tabletDown ? "tablet" : "desktop";
}

/** True where rows render as stacked cards instead of a table. */
export function useCompactList(): boolean {
  return useMediaQuery(COMPACT_LIST_QUERY);
}

/** Control size: large (44px touch targets) on phones, regular elsewhere. */
export function useTouchSize(): "md" | "lg" {
  return useBreakpoint() === "phone" ? "lg" : "md";
}
