export { iconGlyphs } from "./glyphs";
export type { Glyph, GlyphVector } from "./glyphs";

export const iconNames = [
  "home",
  "bank",
  "receipt",
  "wallet",
  "book",
  "chart",
  "file",
  "settings",
  "search",
  "plus",
  "filter",
  "calendar",
  "more",
  "chevron-down",
  "check",
  "arrow-up-right",
  "sparkles",
  "bell",
  "close",
  "upload",
  "menu",
  "inbox",
  "message",
  "users",
  "package",
  "automation",
] as const;

export type IconName = (typeof iconNames)[number];

import { iconGlyphs } from "./glyphs";

const keyByName: Record<IconName, string> = {
  home: "Home",
  bank: "Bank",
  receipt: "Receipt",
  wallet: "Wallet",
  book: "Book",
  chart: "Chart",
  file: "File",
  settings: "Settings",
  search: "Search",
  plus: "Plus",
  filter: "Filter",
  calendar: "Calendar",
  more: "More",
  "chevron-down": "ChevronDown",
  check: "Check",
  "arrow-up-right": "ArrowUpRight",
  sparkles: "Sparkles",
  bell: "Bell",
  close: "Close",
  upload: "Upload",
  menu: "Menu",
  inbox: "Inbox",
  message: "Message",
  users: "Users",
  package: "Package",
  automation: "Automation",
};

export function glyphFor(name: IconName): import("./glyphs").Glyph {
  const glyph = iconGlyphs[keyByName[name]];
  if (!glyph) throw new Error(`Unknown icon: ${name}`);
  return glyph;
}
