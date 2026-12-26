import * as React from "react";

/** One value that is either the caller's (`controlled` is not `undefined`) or
 * the component's own, starting at `initial`. `onChange` hears every change
 * either way. The same rule as the web kit's `use-controllable`. */
export function useControllable<T>(
  controlled: T | undefined,
  initial: T,
  onChange?: (value: T) => void,
): [T, (next: T) => void] {
  const [own, setOwn] = React.useState(initial);
  const isControlled = controlled !== undefined;
  const onChangeRef = React.useRef(onChange);
  onChangeRef.current = onChange;
  const set = React.useCallback(
    (next: T) => {
      if (!isControlled) setOwn(next);
      onChangeRef.current?.(next);
    },
    [isControlled],
  );
  return [isControlled ? controlled : own, set];
}
