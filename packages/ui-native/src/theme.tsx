import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";
import { AccessibilityInfo, Platform, useColorScheme } from "react-native";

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

/** The phone's own "Increase contrast" (iOS) or "High contrast text" (Android). */
function useStrongerContrast(): boolean {
  const [on, setOn] = useState(false);
  useEffect(() => {
    let alive = true;
    const ios = Platform.OS === "ios";
    const ask = ios
      ? AccessibilityInfo.isDarkerSystemColorsEnabled
      : AccessibilityInfo.isHighTextContrastEnabled;
    void Promise.resolve(ask?.call(AccessibilityInfo))
      .then((now) => alive && setOn(now === true))
      .catch(() => undefined);
    const listening = AccessibilityInfo.addEventListener(
      ios ? "darkerSystemColorsChanged" : "highTextContrastChanged",
      setOn,
    );
    return () => {
      alive = false;
      listening?.remove?.();
    };
  }, []);
  return on;
}

/** The same palette, one step stronger: every line that shapes a control is at
 * least 3:1 and the quietest text takes the colour of the next. */
export const strengthened = (colors: SemanticColors): SemanticColors => ({
  ...colors,
  borderDefault: colors.textTertiary,
  borderStrong: colors.textSecondary,
  textTertiary: colors.textSecondary,
});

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
  const stronger = useStrongerContrast();
  const value = useMemo<NativeTheme>(() => {
    const resolved = mode === "system" ? system : mode;
    const colors = resolved === "dark" ? darkColors : lightColors;
    return {
      mode,
      resolved,
      colors: stronger ? strengthened(colors) : colors,
      spacing,
      radius,
      motion,
      sizing,
      typography,
      setMode,
    };
  }, [mode, system, setMode, stronger]);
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
