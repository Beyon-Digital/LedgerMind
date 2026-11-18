import { useCallback, useState } from "react";

import { withViewTransition } from "./motion";

export type ThemeMode = "system" | "light" | "dark";

const key = "ledgermind.admin.theme";

function read(): ThemeMode {
  try {
    const value = window.localStorage.getItem(key);
    return value === "light" || value === "dark" ? value : "system";
  } catch {
    return "system";
  }
}

/** Per-viewer convenience: remembered when storage allows, otherwise follows the system. */
export function useThemeMode(): [ThemeMode, (mode: ThemeMode) => void] {
  const [mode, setMode] = useState<ThemeMode>(read);
  const update = useCallback((next: ThemeMode) => {
    // The whole page cross-fades between light and dark instead of snapping.
    withViewTransition("theme", () => setMode(next));
    try {
      if (next === "system") window.localStorage.removeItem(key);
      else window.localStorage.setItem(key, next);
    } catch {
      // Storage unavailable: the choice applies for this page load only.
    }
  }, []);
  return [mode, update];
}
