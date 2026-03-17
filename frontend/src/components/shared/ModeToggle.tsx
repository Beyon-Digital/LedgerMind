"use client";

import { useModeStore } from "../../lib/stores/mode-store";

export function ModeToggle(): JSX.Element {
  const { mode, setMode } = useModeStore();

  return (
    <div>
      <button type="button" onClick={() => setMode("simple")} disabled={mode === "simple"}>
        Simple
      </button>
      <button type="button" onClick={() => setMode("pro")} disabled={mode === "pro"}>
        Pro
      </button>
    </div>
  );
}
