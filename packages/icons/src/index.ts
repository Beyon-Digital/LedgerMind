export { iconGlyphs } from "./glyphs";
export type { Glyph, GlyphVector } from "./glyphs";

export const iconNames = [
  /* v2.0.1 canonical names (Figma `LM / Icons` masters, file ow2pqKhjHANUgc2VLe4C7g) */
  "home",
  "tasks",
  "money",
  "ask",
  "arrow",
  "back",
  "chevron",
  "down",
  "check",
  "plus",
  "close",
  "search",
  "upload",
  "receipt",
  "bank",
  "shield",
  "clock",
  "warning",
  "link",
  "more",
  "menu",
  "settings",
  "document",
  "trend",
  "mail",
  "refresh",
  /* v1 names kept for existing consumers — do not add new uses */
  "wallet",
  "book",
  "chart",
  "file",
  "filter",
  "calendar",
  "chevron-down",
  "arrow-up-right",
  "sparkles",
  "bell",
  "inbox",
  "message",
  "users",
  "package",
  "automation",
] as const;

export type IconName = (typeof iconNames)[number];

import { iconGlyphs } from "./glyphs";
import { studioGlyphs } from "./studio-glyphs";

const keyByName: Record<IconName, string> = {
  /* v2.0.1 canonical → glyph (design-map `atom.icon.*` adapter mapping) */
  home: "Home",
  tasks: "Inbox",
  money: "Wallet",
  ask: "Sparkles",
  arrow: "ArrowUpRight",
  back: "ArrowLeft",
  chevron: "ChevronRight",
  down: "ChevronDown",
  check: "Check",
  plus: "Plus",
  close: "Close",
  search: "Search",
  upload: "Upload",
  receipt: "Receipt",
  bank: "Bank",
  shield: "Shield",
  clock: "Clock",
  warning: "Warning",
  link: "Link",
  more: "More",
  menu: "Menu",
  settings: "Settings",
  document: "File",
  trend: "Chart",
  mail: "Mail",
  refresh: "Refresh",
  /* v1 aliases */
  wallet: "Wallet",
  book: "Book",
  chart: "Chart",
  file: "File",
  filter: "Filter",
  calendar: "Calendar",
  "chevron-down": "ChevronDown",
  "arrow-up-right": "ArrowUpRight",
  sparkles: "Sparkles",
  bell: "Bell",
  inbox: "Inbox",
  message: "Message",
  users: "Users",
  package: "Package",
  automation: "Automation",
};

export function glyphFor(name: IconName): import("./glyphs").Glyph {
  const glyph = studioGlyphs[keyByName[name]] ?? iconGlyphs[keyByName[name]];
  if (!glyph) throw new Error(`Unknown icon: ${name}`);
  return glyph;
}

export { illustrationArtwork } from "./illustrations";
export type {
  IllustrationArtwork,
  IllustrationName,
  IllustrationPath,
  IllustrationTone,
} from "./illustrations";
