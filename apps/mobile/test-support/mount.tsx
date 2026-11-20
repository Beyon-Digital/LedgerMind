//! Mounting a screen for the native tests: a query client that retries nothing
//! and keeps nothing, the theme, and the safe-area frame a sheet needs. Queries
//! that poll are stopped when the test ends, so no timer outlives it.

import React from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { ThemeProvider } from "@finops/ui-native";

const clients: QueryClient[] = [];

/** Call from `afterEach`: stops every query of every mounted screen. */
export function stopQueries(): void {
  for (const client of clients) {
    void client.cancelQueries();
    client.clear();
  }
  clients.length = 0;
}

const metrics = {
  frame: { x: 0, y: 0, width: 375, height: 812 },
  insets: { top: 0, left: 0, right: 0, bottom: 0 },
};

export function mountScreen(screen: React.ReactNode) {
  const client = new QueryClient({
    // A mutation is kept for five minutes by default, and that timer would hold
    // the test process open after the last test.
    defaultOptions: {
      queries: { retry: false, gcTime: 0 },
      mutations: { gcTime: 0 },
    },
  });
  clients.push(client);
  const wrap = (ui: React.ReactNode) => (
    <SafeAreaProvider initialMetrics={metrics}>
      <QueryClientProvider client={client}>
        <ThemeProvider>{ui}</ThemeProvider>
      </QueryClientProvider>
    </SafeAreaProvider>
  );
  const view = render(wrap(screen));
  return {
    ...view,
    client,
    rerenderScreen: (ui: React.ReactNode) => view.rerender(wrap(ui)),
  };
}
