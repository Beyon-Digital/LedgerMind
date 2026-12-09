/**
 * One colour per area of the business (ADR-0017), so a place is recognised before
 * its name is read: `from` → `to` is its tile's gradient. White sits on every
 * one at 3:1 or better; the same in light and dark.
 */
export const areas = {
  sales: { from: "#f2763a", to: "#d4491c" },
  purchases: { from: "#8f6cf0", to: "#6543cc" },
  banking: { from: "#14a394", to: "#087067" },
  items: { from: "#d48a06", to: "#a86500" },
  reports: { from: "#3f7cf0", to: "#2455c7" },
  accounting: { from: "#27a35c", to: "#17713d" },
  tax: { from: "#e44a82", to: "#b9235c" },
  contacts: { from: "#129bd6", to: "#08709f" },
  settings: { from: "#6b7482", to: "#474f5c" },
  /** The Today hero: the brand's terracotta falling into plum. */
  today: { from: "#c95a2f", to: "#5b2a63" },
} as const;

export type AreaName = keyof typeof areas;
