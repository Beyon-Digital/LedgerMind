import { useCallback, useEffect, useSyncExternalStore } from "react";

export type ThemeMode = "light" | "dark" | "system";
const STORAGE_KEY = "ledgermind.theme";
const THEME_EVENT = "ledgermind:theme-changed";
const media = () => window.matchMedia("(prefers-color-scheme: dark)");
let fallbackMode: ThemeMode = "system";

export function readThemeMode(): ThemeMode {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    return stored === "light" || stored === "dark" || stored === "system" ? stored : "system";
  } catch {
    return fallbackMode;
  }
}

export function applyTheme(mode: ThemeMode): void {
  document.documentElement.dataset.theme =
    mode === "dark" || (mode === "system" && media().matches) ? "dark" : "light";
  // The browser's own chrome (the phone's status bar) takes the page colour.
  const page = getComputedStyle(document.documentElement).getPropertyValue("--bg").trim();
  if (page) document.querySelector('meta[name="theme-color"]')?.setAttribute("content", page);
}

export function bootstrapTheme(): ThemeMode {
  const mode = readThemeMode();
  applyTheme(mode);
  return mode;
}

function subscribeTheme(onChange: () => void): () => void {
  const storage = (event: StorageEvent) => {
    if (event.key === STORAGE_KEY || event.key === null) onChange();
  };
  window.addEventListener(THEME_EVENT, onChange);
  window.addEventListener("storage", storage);
  return () => {
    window.removeEventListener(THEME_EVENT, onChange);
    window.removeEventListener("storage", storage);
  };
}
function subscribeSystemTheme(onChange: () => void): () => void {
  const query = media();
  query.addEventListener("change", onChange);
  return () => query.removeEventListener("change", onChange);
}

/** One theme preference shared by the shell and Settings, with live OS updates. */
export function useTheme(): {
  mode: ThemeMode;
  resolved: "light" | "dark";
  setMode: (mode: ThemeMode) => void;
} {
  const mode = useSyncExternalStore<ThemeMode>(subscribeTheme, readThemeMode, () => "system");
  const systemDark = useSyncExternalStore(
    subscribeSystemTheme,
    () => media().matches,
    () => false,
  );
  const setMode = useCallback((next: ThemeMode) => {
    fallbackMode = next;
    try {
      localStorage.setItem(STORAGE_KEY, next);
    } catch {
      /* Browser storage may be unavailable. */
    }
    applyTheme(next);
    window.dispatchEvent(new Event(THEME_EVENT));
  }, []);
  useEffect(() => {
    applyTheme(mode);
  }, [mode, systemDark]);
  return { mode, resolved: mode === "system" ? (systemDark ? "dark" : "light") : mode, setMode };
}
