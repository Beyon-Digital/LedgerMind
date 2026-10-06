import { useEffect, useState } from "react";

export type ThemeMode = "light" | "dark" | "system";

const STORAGE_KEY = "ledgermind.theme";
const media = () => window.matchMedia("(prefers-color-scheme: dark)");

export function readThemeMode(): ThemeMode {
  const stored = localStorage.getItem(STORAGE_KEY);
  return stored === "light" || stored === "dark" || stored === "system" ? stored : "system";
}

export function applyTheme(mode: ThemeMode): void {
  const dark = mode === "dark" || (mode === "system" && media().matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
}

/** Applies the stored mode immediately (before first paint code runs in
 * main.tsx) — same localStorage key the pre-refactor toggle used. */
export function bootstrapTheme(): ThemeMode {
  const mode = readThemeMode();
  applyTheme(mode);
  return mode;
}

/** Theme state + system-scheme watcher. `setMode` persists and applies;
 * "system" re-resolves live on OS changes. */
export function useTheme(): {
  mode: ThemeMode;
  resolved: "light" | "dark";
  setMode: (m: ThemeMode) => void;
} {
  const [mode, setModeState] = useState<ThemeMode>(readThemeMode);
  const [systemDark, setSystemDark] = useState(() => media().matches);
  useEffect(() => {
    const listener = (event: MediaQueryListEvent) => setSystemDark(event.matches);
    const query = media();
    query.addEventListener("change", listener);
    return () => query.removeEventListener("change", listener);
  }, []);
  const setMode = (next: ThemeMode) => {
    localStorage.setItem(STORAGE_KEY, next);
    setModeState(next);
    applyTheme(next);
  };
  useEffect(() => {
    applyTheme(mode);
  }, [mode, systemDark]);
  return { mode, resolved: mode === "system" ? (systemDark ? "dark" : "light") : mode, setMode };
}
