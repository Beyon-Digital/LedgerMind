import * as React from "react";

import { cn } from "../lib/utils";

/**
 * A row that leaves a list (ADR-0013): when `leaving` turns true its content
 * takes a tint (success for an approval, neutral for a rejection), then it
 * collapses and `onCollapsed` fires once so the caller can drop it. Siblings
 * close up as the height shrinks. A timer backs the transition end so it also
 * completes when motion is reduced or the browser skips the transition.
 */
export function CollapsingRow({
  as: Tag = "div",
  leaving,
  tone = "success",
  onCollapsed,
  className,
  children,
}: {
  /** `li` when the row sits in a list. */
  as?: "div" | "li";
  leaving: boolean;
  tone?: "success" | "neutral";
  onCollapsed?: () => void;
  className?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  const finished = React.useRef(false);
  const callback = React.useRef(onCollapsed);
  callback.current = onCollapsed;

  const finish = React.useCallback(() => {
    if (finished.current) return;
    finished.current = true;
    callback.current?.();
  }, []);

  React.useEffect(() => {
    if (!leaving) {
      finished.current = false;
      return undefined;
    }
    const timer = setTimeout(finish, 520);
    return () => clearTimeout(timer);
  }, [leaving, finish]);

  return (
    <Tag
      data-slot="collapsing-row"
      data-leaving={leaving ? "true" : "false"}
      data-tone={tone}
      className={cn("motion-row-leave", className)}
      onTransitionEnd={(event) => {
        if (event.target === event.currentTarget && event.propertyName === "grid-template-rows") {
          finish();
        }
      }}
    >
      <div>{children}</div>
    </Tag>
  );
}
