import * as React from "react";

import { cn } from "../lib/utils";

export interface TabItemProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  selected?: boolean;
}

/** TabItem — Figma atom: h36 r10, selected = accent-subtle + accent-strong. */
export function TabItem({ selected = false, className, type = "button", ...props }: TabItemProps) {
  return (
    <button
      type={type}
      aria-pressed={selected}
      className={cn("fu-reset fu-tab fu-focusable", selected && "fu-tab--selected", className)}
      {...props}
    />
  );
}

export interface SegmentedControlProps extends React.HTMLAttributes<HTMLDivElement> {
  children: React.ReactNode;
}

/** SegmentedControl — Figma molecule: surface/secondary track (pad 2, h40 =
 * 36px TabItem + 2px padding each side, so tabs never overflow the track),
 * TabItems inside; used by ReconciliationWorkbench + record views. */
export function SegmentedControl({ className, style, children, ...props }: SegmentedControlProps) {
  return (
    <div
      role="tablist"
      className={cn("fu-reset fu-segmented", className)}
      style={{
        display: "inline-flex",
        // On a narrow screen the row scrolls inside itself, not the page.
        maxWidth: "100%",
        overflowX: "auto",
        alignItems: "center",
        gap: 2,
        height: 40,
        padding: 2,
        borderRadius: "var(--lm-radius-card)",
        background: "var(--lm-surface-secondary)",
        ...style,
      }}
      {...props}
    >
      {children}
    </div>
  );
}

/** Convenience: value-driven segmented control. */
export function Segmented<T extends string>({
  options,
  value,
  onChange,
  ...props
}: Omit<SegmentedControlProps, "children" | "onChange"> & {
  options: Array<{ value: T; label: React.ReactNode }>;
  value: T;
  onChange: (value: T) => void;
}) {
  return (
    <SegmentedControl {...props}>
      {options.map((opt) => (
        <TabItem
          key={opt.value}
          role="tab"
          aria-selected={opt.value === value}
          selected={opt.value === value}
          onClick={() => onChange(opt.value)}
        >
          {opt.label}
        </TabItem>
      ))}
    </SegmentedControl>
  );
}
