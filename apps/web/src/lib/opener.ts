import { useMemo, useRef } from "react";

/** Where focus goes when an overlay that was opened from a control closes. An
 * overlay opened by state has no trigger for Radix to return to, so the page
 * remembers it. */
export function useOpener(): { remember: () => void; restore: (event: Event) => void } {
  const opener = useRef<HTMLElement | null>(null);
  return useMemo(
    () => ({
      remember: () => {
        opener.current =
          document.activeElement instanceof HTMLElement ? document.activeElement : null;
      },
      restore: (event) => {
        // A control that is gone (a removed row, a closed menu) cannot take it.
        if (!opener.current?.isConnected) return;
        event.preventDefault();
        opener.current.focus();
      },
    }),
    [],
  );
}
