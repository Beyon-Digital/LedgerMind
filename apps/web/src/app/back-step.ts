//! A step inside a screen that has no address of its own (an opened row, a
//! confirm view, a later page of a short form). While such a step is open, the
//! header's Back leaves the step, not the screen.

import { createContext, useContext, useEffect, useRef } from "react";

export type BackStep = () => void;

/** The shell's register: returns how to withdraw the step again. */
export const BackStepContext = createContext<((step: BackStep) => () => void) | null>(null);

/** Give Back this step while one is open; pass `null` at the screen's top. */
export function useBackStep(step: BackStep | null): void {
  const register = useContext(BackStepContext);
  const latest = useRef(step);
  latest.current = step;
  const open = step !== null;
  useEffect(() => {
    if (!register || !open) return;
    return register(() => latest.current?.());
  }, [register, open]);
}
