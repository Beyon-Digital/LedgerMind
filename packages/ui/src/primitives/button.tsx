import { cva, type VariantProps } from "class-variance-authority";
import { Slot } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

/**
 * Button per the shared design specification: 40px tall (32px compact), 44px
 * on a touch screen (`pointer: coarse`), radius 8, sm/500 text, plain-verb labels. One primary button per view.
 * Disabled is 50% opacity with no hover. Focus ring comes from the
 * [data-slot]:focus-visible rule in the web app's spec-guard.css.
 */
const buttonVariants = cva(
  [
    "inline-flex shrink-0 items-center justify-center gap-2 whitespace-nowrap",
    "rounded-md text-sm font-medium transition-colors duration-150 ease-out",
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
}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { className, variant, size, asChild = false, type, ...props },
  ref,
) {
  const Comp = asChild ? Slot.Root : "button";
  return (
    <Comp
      ref={ref}
      data-slot="button"
      // A bare <button> inside a form submits it; make that opt-in.
      {...(asChild ? {} : { type: type ?? "button" })}
      className={cn(buttonVariants({ variant, size }), className)}
      {...props}
    />
  );
});

export { buttonVariants };
