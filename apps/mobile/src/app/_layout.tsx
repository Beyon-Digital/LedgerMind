import React, { useEffect, useMemo, useState } from "react";
import { AppState } from "react-native";
import {
  DarkTheme,
  DefaultTheme,
  Stack,
  ThemeProvider as NavigationTheme,
} from "expo-router";
import { GestureHandlerRootView } from "react-native-gesture-handler";
import { SafeAreaProvider } from "react-native-safe-area-context";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { QueryClientProvider } from "@tanstack/react-query";
import {
  ThemeProvider,
  ToastHost,
  useTheme,
  type ThemeMode,
  type ThemePersister,
} from "@finops/ui-native";
import { StatusBar } from "expo-status-bar";

import { AppLock } from "../components/app-lock";
import { configureApiClient } from "../lib/api";
import { hydrateAppLock } from "../lib/app-lock";
import { restoreSession, resumeSession } from "../lib/auth";
import { hydrateWorkspace } from "../lib/workspace";
import { bindWorkspaceCache, createAppQueryClient } from "../lib/query";

const themePersister: ThemePersister = {
  read: async () => {
    try {
      const v = await AsyncStorage.getItem("ledgermind.theme");
      return v === "light" || v === "dark" || v === "system"
        ? (v as ThemeMode)
        : null;
    } catch {
      return null;
    }
  },
  write: async (value) => {
    try {
      await AsyncStorage.setItem("ledgermind.theme", value);
    } catch {
      /* ignore */
    }
  },
};

/** Theme-aware system bar — dark content on light theme and vice versa. */
function ThemedStatusBar(): React.JSX.Element {
  const { resolved } = useTheme();
  return <StatusBar style={resolved === "dark" ? "light" : "dark"} />;
}

/** Native headers and bars follow the app's own light or dark and its
 * colours, not the navigation library's defaults. */
function ThemedNavigation({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors, resolved } = useTheme();
  const base = resolved === "dark" ? DarkTheme : DefaultTheme;
  const theme = {
    ...base,
    colors: {
      ...base.colors,
      primary: colors.accentDefault,
      background: colors.bgBase,
      card: colors.surfacePrimary,
      text: colors.textPrimary,
      border: colors.borderDefault,
    },
  };
  return <NavigationTheme value={theme}>{children}</NavigationTheme>;
}

export default function RootLayout(): React.JSX.Element {
  const [ready, setReady] = useState(false);
  const client = useMemo(() => {
    configureApiClient();
    const c = createAppQueryClient();
    bindWorkspaceCache(c);
    return c;
  }, []);

  useEffect(() => {
    void (async () => {
      await Promise.all([restoreSession(), hydrateWorkspace()]);
      // After the session: only a signed-in app has anything to lock.
      await hydrateAppLock();
      setReady(true);
    })();
  }, []);

  useEffect(() => {
    const following = AppState.addEventListener("change", (next) => {
      if (next === "active") void resumeSession();
    });
    return () => following.remove();
  }, []);

  if (!ready) {
    return <GestureHandlerRootView style={{ flex: 1 }} />;
  }

  return (
    <GestureHandlerRootView style={{ flex: 1 }}>
      <SafeAreaProvider>
        <ThemeProvider persister={themePersister}>
          <ThemedStatusBar />
          <QueryClientProvider client={client}>
            <AppLock>
              <ThemedNavigation>
                <Stack
                  screenOptions={{ headerShown: false, animation: "fade" }}
                />
              </ThemedNavigation>
              <ToastHost />
            </AppLock>
          </QueryClientProvider>
        </ThemeProvider>
      </SafeAreaProvider>
    </GestureHandlerRootView>
  );
}
