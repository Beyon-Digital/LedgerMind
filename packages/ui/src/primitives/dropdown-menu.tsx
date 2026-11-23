import { DropdownMenu as MenuPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

export const DropdownMenu = MenuPrimitive.Root;
export const DropdownMenuTrigger = MenuPrimitive.Trigger;
export const DropdownMenuGroup = MenuPrimitive.Group;

export type DropdownMenuContentProps = React.ComponentPropsWithoutRef<typeof MenuPrimitive.Content>;

/**
 * Menu surface per the shared specification and the composer add menu
 * reference: surface fill, 1px border, radius 12, overlay shadow, 4px inset so
 * rows sit clear of the edge. Arrow keys move, Enter chooses, Esc closes and
 * returns focus to the trigger (Radix).
 */
export const DropdownMenuContent = React.forwardRef<
  React.ComponentRef<typeof MenuPrimitive.Content>,
  DropdownMenuContentProps
>(function DropdownMenuContent({ className, align = "start", sideOffset = 8, ...props }, ref) {
  return (
    <MenuPrimitive.Portal>
      <MenuPrimitive.Content
        ref={ref}
        data-slot="dropdown-menu-content"
        align={align}
        sideOffset={sideOffset}
        collisionPadding={16}
        className={cn(
          "motion-fade-in z-50 min-w-menu max-w-menu overflow-hidden rounded-lg border border-border bg-surface p-1 text-text shadow-overlay",
          className,
        )}
        {...props}
      />
    </MenuPrimitive.Portal>
  );
});

export interface DropdownMenuItemProps
  extends React.ComponentPropsWithoutRef<typeof MenuPrimitive.Item> {
  /** A 16px Lucide icon. Decorative: the label names the row. */
  icon?: React.ReactNode;
  /** Shortcut text, right aligned, only where the shortcut exists. */
  shortcut?: string;
}

/** One row: icon, label, optional shortcut. 36px tall, hover and keyboard focus on surface-2. */
export const DropdownMenuItem = React.forwardRef<
  React.ComponentRef<typeof MenuPrimitive.Item>,
  DropdownMenuItemProps
>(function DropdownMenuItem({ className, icon, shortcut, children, ...props }, ref) {
  return (
    <MenuPrimitive.Item
      ref={ref}
      data-slot="dropdown-menu-item"
      className={cn(
        "flex h-9 cursor-pointer select-none items-center gap-3 rounded-md px-3 text-sm text-text outline-none",
        "data-[disabled]:cursor-not-allowed data-[disabled]:opacity-50 data-[highlighted]:bg-surface-2",
        "[&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:stroke-icon [&_svg]:text-text-2",
        className,
      )}
      {...props}
    >
      {icon ? <span aria-hidden="true">{icon}</span> : null}
      <span className="flex-1">{children}</span>
      {shortcut ? <span className="text-xs text-text-3">{shortcut}</span> : null}
    </MenuPrimitive.Item>
  );
});

/** A 1px divider between groups of rows. */
export const DropdownMenuSeparator = React.forwardRef<
  React.ComponentRef<typeof MenuPrimitive.Separator>,
  React.ComponentPropsWithoutRef<typeof MenuPrimitive.Separator>
>(function DropdownMenuSeparator({ className, ...props }, ref) {
  return (
    <MenuPrimitive.Separator
      ref={ref}
      data-slot="dropdown-menu-separator"
      className={cn("-mx-1 my-1 h-px bg-border", className)}
      {...props}
    />
  );
});

/** A group heading inside a menu, xs on text-3. */
export const DropdownMenuLabel = React.forwardRef<
  React.ComponentRef<typeof MenuPrimitive.Label>,
  React.ComponentPropsWithoutRef<typeof MenuPrimitive.Label>
>(function DropdownMenuLabel({ className, ...props }, ref) {
  return (
    <MenuPrimitive.Label
      ref={ref}
      data-slot="dropdown-menu-label"
      className={cn("px-3 py-1 text-xs font-medium text-text-3", className)}
      {...props}
    />
  );
});
