"use client";

import { useEffect, useState } from "react";

const MODE_KEY = "ledgermind_mode";
export type AppMode = "simple" | "pro";
const listeners = new Set<(mode: AppMode) => void>();
let currentMode: AppMode = "simple";

function readMode(): AppMode {
  if (typeof window === "undefined") {
    return "simple";
  }
  const stored = window.localStorage.getItem(MODE_KEY);
  return stored === "pro" ? "pro" : "simple";
}

export function useModeStore(): { mode: AppMode; setMode: (mode: AppMode) => void; simpleMode: boolean } {
  const [mode, setModeState] = useState<AppMode>(currentMode);

  useEffect(() => {
    currentMode = readMode();
    setModeState(currentMode);
    const onModeChanged = (nextMode: AppMode): void => setModeState(nextMode);
    listeners.add(onModeChanged);
    return () => {
      listeners.delete(onModeChanged);
    };
  }, []);

  const setMode = (nextMode: AppMode): void => {
    currentMode = nextMode;
    setModeState(nextMode);
    if (typeof window !== "undefined") {
      window.localStorage.setItem(MODE_KEY, nextMode);
    }
    listeners.forEach((listener) => listener(nextMode));
  };

  return { mode, setMode, simpleMode: mode === "simple" };
}
