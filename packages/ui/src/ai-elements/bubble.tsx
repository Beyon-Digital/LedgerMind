import { cva, type VariantProps } from "class-variance-authority";
import * as React from "react";

import { cn } from "../lib/utils";

/** The specification's two treatments: a person's message sits in a surface-2
 * block; the assistant writes plain prose on the page. */
const bubbleVariants = cva("flex min-w-0 flex-col text-base text-text", {
  variants: {
    variant: {
      secondary: "max-w-4/5 rounded-lg bg-surface-2 px-4 py-2",
      ghost: "w-full max-w-full",
    },
  },
  defaultVariants: { variant: "secondary" },
});

export function Bubble({
  variant,
  className,
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof bubbleVariants>) {
  return (
    <div
      data-slot="bubble"
      data-variant={variant ?? "secondary"}
      className={cn(bubbleVariants({ variant }), className)}
      {...props}
    />
  );
}

export function BubbleContent({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="bubble-content"
      className={cn("min-w-0 max-w-full break-words", className)}
      {...props}
    />
  );
}
