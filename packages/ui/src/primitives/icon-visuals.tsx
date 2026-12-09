import * as React from "react";
import type { IconName } from "@finops/icons";
import { RadioGroup, Slot } from "radix-ui";

import { Icon } from "../components/icon";
import { cn } from "../lib/utils";

/* The shared visual vocabulary for finding things by sight. Icons are always
 * decorative: the text beside them carries the meaning. */

const CHIP_SIZES = {
  sm: { box: "size-8 rounded-md text-xs", icon: 16 },
  md: { box: "size-10 rounded-lg text-sm", icon: 20 },
  lg: { box: "size-12 rounded-lg text-base", icon: 24 },
} as const;

const CHIP_TONES = {
  accent: "bg-surface-2 text-accent",
  solid: "bg-accent text-accent-fg",
  muted: "bg-surface-2 text-text-2",
  success: "bg-surface-2 text-success",
  danger: "bg-surface-2 text-danger",
} as const;

export interface IconChipProps extends React.ComponentPropsWithoutRef<"span"> {
  icon?: IconName;
  /** Two letters for a person or company, shown instead of an icon. */
  initials?: string;
  size?: keyof typeof CHIP_SIZES;
  tone?: keyof typeof CHIP_TONES;
}

/** A rounded square that leads a row, heading or tile. */
export function IconChip({
  icon,
  initials,
  size = "md",
  tone = "accent",
  className,
  ...props
}: IconChipProps) {
  const shape = CHIP_SIZES[size];
  return (
    <span
      data-slot="icon-chip"
      aria-hidden="true"
      className={cn(
        "inline-flex shrink-0 items-center justify-center font-semibold uppercase",
        shape.box,
        CHIP_TONES[tone],
        className,
      )}
      {...props}
    >
      {initials ? initials.slice(0, 2) : icon ? <Icon name={icon} size={shape.icon} /> : null}
    </span>
  );
}

/** Tiles three across on a phone, up to six on a wide screen. */
export function TileGrid({ className, ...props }: React.ComponentPropsWithoutRef<"ul">) {
  return (
    <ul
      className={cn(
        "m-0 grid list-none grid-cols-3 gap-2 p-0 md:grid-cols-4 lg:grid-cols-6",
        className,
      )}
      {...props}
    />
  );
}

const TILE =
  "flex w-full cursor-pointer flex-col items-center gap-2 rounded-card border border-border bg-surface px-2 py-4 text-center text-sm font-medium text-text hover:border-border-strong";

export interface IconTileProps extends React.ComponentPropsWithoutRef<"button"> {
  icon: IconName;
  label: string;
  /** Fills the icon, for the few tiles that should be found first. */
  featured?: boolean;
  /** Render as the single child element (a router link) instead of a button. */
  asChild?: boolean;
}

/** A destination or action as a large icon over its name. */
export function IconTile({
  icon,
  label,
  featured = false,
  asChild = false,
  className,
  children,
  ...props
}: IconTileProps) {
  const Comp = asChild ? Slot.Root : "button";
  return (
    <Comp
      data-slot="tool-tile"
      className={cn(TILE, className)}
      {...(asChild ? {} : { type: "button" as const })}
      {...props}
    >
      <IconChip icon={icon} size="lg" tone={featured ? "solid" : "accent"} />
      <Slot.Slottable>{children}</Slot.Slottable>
      {label}
    </Comp>
  );
}

export interface ChoiceOption<Value extends string> {
  value: Value;
  label: string;
  icon: IconName;
}

const BAR_ITEM =
  "inline-flex h-11 cursor-pointer items-center gap-2 rounded-control border border-border bg-surface px-4 text-sm font-medium text-text hover:border-border-strong";

/** Pick one of a few options by its picture: a radio group drawn as tiles, or as
 * a compact `bar` where it switches what the page below shows. */
export function ChoiceTiles<Value extends string>({
  label,
  value,
  options,
  onChange,
  disabled,
  layout = "tiles",
  className,
}: {
  layout?: "tiles" | "bar";
  /** Accessible name of the group. */
  label: string;
  value: Value;
  options: ReadonlyArray<ChoiceOption<Value>>;
  onChange: (value: Value) => void;
  disabled?: boolean;
  className?: string;
}) {
  return (
    <RadioGroup.Root
      aria-label={label}
      value={value}
      disabled={disabled}
      onValueChange={(next) => onChange(next as Value)}
      className={cn(
        layout === "bar"
          ? "flex flex-wrap gap-2"
          : "grid grid-cols-3 gap-2 md:grid-cols-4 lg:grid-cols-6",
        className,
      )}
    >
      {options.map((option) => {
        const selected = option.value === value;
        if (layout === "bar") {
          return (
            <RadioGroup.Item
              key={option.value}
              value={option.value}
              data-slot="tool-tile"
              className={cn(
                BAR_ITEM,
                selected && "border-accent bg-accent text-accent-fg hover:border-accent",
              )}
            >
              <span aria-hidden="true" className={cn("inline-flex", !selected && "text-accent")}>
                <Icon name={option.icon} size={18} />
              </span>
              {option.label}
            </RadioGroup.Item>
          );
        }
        return (
          <RadioGroup.Item
            key={option.value}
            value={option.value}
            data-slot="tool-tile"
            className={cn(TILE, selected && "border-accent hover:border-accent")}
          >
            <IconChip icon={option.icon} size="md" tone={selected ? "solid" : "accent"} />
            {option.label}
          </RadioGroup.Item>
        );
      })}
    </RadioGroup.Root>
  );
}

/** A section heading with its picture. */
export function SectionTitle({
  icon,
  as: Heading = "h2",
  aside,
  className,
  children,
  ...props
}: React.ComponentPropsWithoutRef<"h2"> & {
  icon: IconName;
  as?: "h2" | "h3";
  /** Right-aligned action or count. */
  aside?: React.ReactNode;
}) {
  return (
    <div className={cn("flex items-center gap-3", className)}>
      <IconChip icon={icon} size="sm" />
      <Heading className="m-0 min-w-0 flex-1 text-base font-semibold text-text" {...props}>
        {children}
      </Heading>
      {aside}
    </div>
  );
}
