import * as React from "react";

/**
 * True for `ms` after `trigger` turns true, then false again. Drives a button's
 * `succeeded` state: pass the mutation's `isSuccess`.
 */
export function useFlash(trigger: boolean, ms = 1200): boolean {
  const [on, setOn] = React.useState(false);
  React.useEffect(() => {
    if (!trigger) return undefined;
    setOn(true);
    const timer = setTimeout(() => setOn(false), ms);
    return () => clearTimeout(timer);
  }, [trigger, ms]);
  return on;
}
