import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";
import { useColorScheme } from "react-native";

import {
  darkColors,
  lightColors,
  motion,
  radius,
  sizing,
  spacing,
  typography,
  type SemanticColors,
} from "@finops/design-tokens";

export type ThemeMode = "light" | "dark" | "system";
export type ResolvedTheme = "light" | "dark";

export interface NativeTheme {
  mode: ThemeMode;
  resolved: ResolvedTheme;
  colors: SemanticColors;
  spacing: typeof spacing;
  radius: typeof radius;
  motion: typeof motion;
  sizing: typeof sizing;
  typography: typeof typography;
  setMode: (mode: ThemeMode) => void;
}

const ThemeContext = createContext<NativeTheme | null>(null);

export const THEME_STORAGE_KEY = "ledgermind.theme";

/** Persists `mode` — AsyncStorage on the app side injects this (the package
 * stays storage-free so tests and other hosts can wire their own). */
export type ThemePersister = {
  read: () => Promise<ThemeMode | null>;
  write: (mode: ThemeMode) => Promise<void>;
};

export function ThemeProvider({
  persister,
  initialMode = "system",
  children,
}: {
  persister?: ThemePersister;
  initialMode?: ThemeMode;
  children: React.ReactNode;
}): React.JSX.Element {
  const system = useColorScheme() === "dark" ? "dark" : "light";
  const [mode, setModeState] = useState<ThemeMode>(initialMode);
  useEffect(() => {
    let alive = true;
    void persister?.read().then((stored) => {
      if (alive && stored) setModeState(stored);
    });
    return () => {
      alive = false;
    };
  }, [persister]);
  const setMode = useCallback(
    (next: ThemeMode) => {
      setModeState(next);
      void persister?.write(next);
    },
    [persister],
  );
  const value = useMemo<NativeTheme>(() => {
    const resolved = mode === "system" ? system : mode;
    return {
      mode,
      resolved,
      colors: resolved === "dark" ? darkColors : lightColors,
      spacing,
      radius,
      motion,
      sizing,
      typography,
      setMode,
    };
  }, [mode, system, setMode]);
  return (
    <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>
  );
}

export function useTheme(): NativeTheme {
  const theme = useContext(ThemeContext);
  if (!theme)
    throw new Error("ui-native components must render inside <ThemeProvider>");
  return theme;
}
