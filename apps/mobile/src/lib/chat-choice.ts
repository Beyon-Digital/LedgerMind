//! The chat picked in the history sheet, handed to Copilot underneath it.

import { useSyncExternalStore } from "react";

let choice: string | null = null;
const listeners = new Set<() => void>();

/** Sets (or, with null, takes) the pick. */
export function chooseChat(id: string | null): void {
  choice = id;
  listeners.forEach((listener) => listener());
}

export function useChatChoice(): string | null {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => choice,
  );
}
