import type { Glyph } from "./glyphs";

/** Optically inset 24px glyphs. Each path keeps round-stroke clearance at
 * every edge; aliases share the same drawing on web and native. */
const line = (...paths: string[]): Glyph => ({
  viewBox: "0 0 24 24",
  stroke: paths.map((d) => ({ d, strokeWidth: 1.75 })),
});
export const studioGlyphs: Record<string, Glyph> = {
  Home: line("M3 10L12 3L21 10V20H15V14H9V20H3Z"),
  Inbox: line("M4 4H20V20H4Z", "M4 13H8L10 16H14L16 13H20", "M8 8H16"),
  Wallet: line(
    "M4 7V5Q4 3 6 3H18V7",
    "M4 7H20V21H5Q3 21 3 19V9Q3 7 5 7Z",
    "M16 12H20V17H16Q14 17 14 14.5Q14 12 16 12Z",
  ),
  Sparkles: line(
    "M12 3L14.5 9.5L21 12L14.5 14.5L12 21L9.5 14.5L3 12L9.5 9.5Z",
    "M20 3V7M18 5H22",
  ),
  ArrowUpRight: line("M5 19L19 5M7 5H19V17"),
  ArrowLeft: line("M20 12H4M10 6L4 12L10 18"),
  ChevronRight: line("M9 5L16 12L9 19"),
  ChevronDown: line("M5 8L12 15L19 8"),
  Check: line("M4 12L9 17L20 6"),
  Plus: line("M12 4V20M4 12H20"),
  Close: line("M5 5L19 19M19 5L5 19"),
  Search: line(
    "M16.5 10A6.5 6.5 0 1 1 3.5 10A6.5 6.5 0 1 1 16.5 10Z",
    "M15 15L21 21",
  ),
  Upload: line("M12 16V3M7 8L12 3L17 8", "M4 15V21H20V15"),
  Receipt: line("M5 3H19V21L15.5 19L12 21L8.5 19L5 21Z", "M9 8H15M9 12H15"),
  Bank: line("M3 9L12 3L21 9Z", "M5 12V18M10 12V18M14 12V18M19 12V18M3 21H21"),
  Shield: line("M12 3L20 6V12Q20 18 12 21Q4 18 4 12V6Z", "M8 12L11 15L16 9"),
  Clock: line("M21 12A9 9 0 1 1 3 12A9 9 0 1 1 21 12Z", "M12 7V12L16 14"),
  Warning: line("M12 3L22 20H2Z", "M12 9V13M12 16V16.5"),
  Link: line(
    "M10 7L12 5A5 5 0 0 1 19 12L17 14",
    "M14 17L12 19A5 5 0 0 1 5 12L7 10",
    "M8 16L16 8",
  ),
  More: {
    viewBox: "0 0 24 24",
    fill: [
      {
        d: "M5 10A2 2 0 1 1 5 14A2 2 0 1 1 5 10M12 10A2 2 0 1 1 12 14A2 2 0 1 1 12 10M19 10A2 2 0 1 1 19 14A2 2 0 1 1 19 10",
      },
    ],
  },
  Menu: line("M4 6H20M4 12H20M4 18H20"),
  Settings: line(
    "M9 3H15L16 6L19 7L21 10V14L19 17L16 18L15 21H9L8 18L5 17L3 14V10L5 7L8 6Z",
    "M15.5 12A3.5 3.5 0 1 1 8.5 12A3.5 3.5 0 1 1 15.5 12Z",
  ),
  File: line("M5 3H14L19 8V21H5Z", "M14 3V8H19M8 12H16M8 16H14"),
  Chart: line("M4 3V20H21M8 15L12 10L16 12L21 5"),
  Mail: line("M3 5H21V19H3Z", "M3 6L12 13L21 6"),
  Refresh: line(
    "M20 9A8 8 0 0 0 6 6L3 9M3 4V9H8",
    "M4 15A8 8 0 0 0 18 18L21 15M16 15H21V20",
  ),
  Book: line(
    "M12 5Q7 2 3 4V20Q7 18 12 21Q17 18 21 20V4Q17 2 12 5Z",
    "M12 5V21",
  ),
  Filter: line("M3 5H21L14 13V19L10 21V13Z"),
  Calendar: line(
    "M4 5H20V21H4Z",
    "M8 3V7M16 3V7M4 10H20M8 14H10M14 14H16M8 18H10",
  ),
  Bell: line("M5 17H19L17 14V9A5 5 0 0 0 7 9V14Z", "M10 21H14M12 3V4"),
  Message: line("M4 3H20V17H10L4 21Z", "M8 8H16M8 12H14"),
  Users: line(
    "M15 7A3 3 0 1 1 9 7A3 3 0 1 1 15 7Z",
    "M5 21V18Q5 13 12 13Q19 13 19 18V21M19 4Q23 8 19 11M22 14V19M5 4Q1 8 5 11M2 14V19",
  ),
  Package: line(
    "M3 7L12 3L21 7V17L12 21L3 17Z",
    "M3 7L12 12L21 7M12 12V21M8 5L17 10",
  ),
  Automation: line("M13 2L4 14H11L10 22L20 9H13Z"),
};
