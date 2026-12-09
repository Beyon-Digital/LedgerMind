import { cva, type VariantProps } from "class-variance-authority";
import { LoaderCircle } from "../icons";
import { Slot } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";
import { SuccessMark } from "./success-mark";

/**
 * Button per the shared design specification: 40px tall (32px compact), 44px
 * on a touch screen (`pointer: coarse`), radius 8, sm/500 text, plain-verb labels. One primary button per view.
 * Disabled is 50% opacity with no hover. Focus ring comes from the
 * [data-slot]:focus-visible rule in the web app's spec-guard.css. The press
 * scale and its spring release come from the web app's motion.css (ADR-0013).
 */
const buttonVariants = cva(
  [
    "relative inline-flex shrink-0 items-center justify-center gap-2 whitespace-nowrap",
    "rounded-control text-sm font-medium transition-colors duration-150 ease-out",
    "disabled:pointer-events-none disabled:opacity-50",
    "[&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:stroke-icon",
  ],
  {
    variants: {
      variant: {
        primary: "border border-transparent bg-accent text-accent-fg hover:bg-accent-hover",
        secondary: "border border-border-strong bg-transparent text-text hover:bg-surface-2",
        ghost: "border border-transparent bg-transparent text-text hover:bg-surface-2",
        // Filled danger is reserved for the final confirm dialog.
        destructive: "border border-border-strong bg-transparent text-danger hover:bg-surface-2",
        "destructive-confirm":
          "border border-transparent bg-danger text-accent-fg hover:opacity-90",
      },
      size: {
        default: "h-10 px-4 pointer-coarse:h-11",
        compact: "h-8 px-3 pointer-coarse:h-11",
        icon: "size-10 pointer-coarse:size-11",
      },
    },
    defaultVariants: { variant: "secondary", size: "default" },
  },
);

export interface ButtonProps
  extends React.ComponentPropsWithoutRef<"button">,
    VariantProps<typeof buttonVariants> {
  /** Render the child element (for example a router link) with button styling. */
  asChild?: boolean;
  /**
   * A request is in flight. The label stays in place (so the width holds) under a
   * spinner, the button is busy and ignores clicks, and it keeps focus. Not for
   * `asChild`.
   */
  pending?: boolean;
  /**
   * The request just succeeded. A check replaces the label for a moment; drive it
   * with `useFlash(mutation.isSuccess)`. Never use it on a button whose success
   * ends the flow: navigate to a completion page instead. Not for `asChild`.
   */
  succeeded?: boolean;
}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  {
    className,
    variant,
    size,
    asChild = false,
    type,
    pending = false,
    succeeded = false,
    onClick,
    children,
    ...props
  },
  ref,
) {
  if (asChild) {
    return (
      <Slot.Root
        ref={ref}
        data-slot="button"
        className={cn(buttonVariants({ variant, size }), className)}
        onClick={onClick}
        {...props}
      >
        {children}
      </Slot.Root>
    );
  }
  const overlay = pending || succeeded;
  return (
    <button
      {...props}
      ref={ref}
      data-slot="button"
      // A bare <button> inside a form submits it; make that opt-in.
      type={type ?? "button"}
      aria-busy={pending || undefined}
      // aria-disabled, not disabled, while pending: the button keeps focus and
      // does not dim, but a second click does nothing.
      aria-disabled={pending || props["aria-disabled"]}
      data-pending={pending || undefined}
      className={cn(buttonVariants({ variant, size }), pending && "cursor-progress", className)}
      onClick={(event) => {
        if (pending) {
          event.preventDefault();
          return;
        }
        onClick?.(event);
      }}
    >
      {overlay ? (
        <>
          <span
            className={cn(
              "inline-flex items-center justify-center gap-2 transition-opacity duration-150 ease-out",
              "opacity-0",
            )}
          >
            {children}
          </span>
          <span aria-hidden="true" className="absolute inset-0 flex items-center justify-center">
            {pending ? (
              <LoaderCircle className="motion-spin" />
            ) : (
              <SuccessMark className="size-4 text-current" />
            )}
          </span>
        </>
      ) : (
        children
      )}
    </button>
  );
});

export { buttonVariants };
