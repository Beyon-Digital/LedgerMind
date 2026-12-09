import type { Glyph } from "./glyphs";

/** Ledger studio glyphs. The clipped paper corner, paired ledger rules and
 * inset registration square are drawn on one 24px grid for DOM and native.
 * Functional arrows stay deliberately simple; subject icons carry the motif. */
const line = (...paths: string[]): Glyph => ({
  viewBox: "0 0 24 24",
  stroke: paths.map((d) => ({ d, strokeWidth: 1.65 })),
});
const marked = (paths: string[], mark: string): Glyph => ({
  ...line(...paths),
  fill: [{ d: mark }],
});

export const studioGlyphs: Record<string, Glyph> = {
  Home: marked(
    [
      "M3.5 10L12 3.5L20.5 10V19A1.5 1.5 0 0 1 19 20.5H5A1.5 1.5 0 0 1 3.5 19Z",
      "M8 20V13H16V20M8 9.5H16",
    ],
    "M10.7 6.8H13.3V9.4H10.7Z",
  ),
  Inbox: marked(
    [
      "M4 5H15.5L20 9.5V19A1.5 1.5 0 0 1 18.5 20.5H5.5A1.5 1.5 0 0 1 4 19Z",
      "M15.5 5V9.5H20M4 14H8L10 17H14L16 14H20M8 9H12",
    ],
    "M7.2 2.5H11.8V4.2H7.2Z",
  ),
  Wallet: marked(
    [
      "M4 6.5L17 3.5V7M5 7H18.5L21 9.5V19A1.5 1.5 0 0 1 19.5 20.5H5A2 2 0 0 1 3 18.5V8.5A2 2 0 0 1 5 6.5",
      "M21 12H16A2.5 2.5 0 0 0 16 17H21M7 10.5H11",
    ],
    "M16.7 13.5H18.7V15.5H16.7Z",
  ),
  Sparkles: marked(
    [
      "M4 8.5V5A1.5 1.5 0 0 1 5.5 3.5H14M20 15.5V19A1.5 1.5 0 0 1 18.5 20.5H10",
      "M12 6L13.8 10.2L18 12L13.8 13.8L12 18L10.2 13.8L6 12L10.2 10.2Z",
    ],
    "M18 3H21V6H18ZM3 18H6V21H3Z",
  ),
  ArrowUpRight: line("M5 18.5L18.5 5M8.5 5H18.5V15", "M5 12V18.5H11.5"),
  ArrowLeft: line("M20 12H4M10 6L4 12L10 18"),
  Share: line(
    "M20 5.5A2.5 2.5 0 1 1 15 5.5A2.5 2.5 0 1 1 20 5.5Z",
    "M9 12A2.5 2.5 0 1 1 4 12A2.5 2.5 0 1 1 9 12Z",
    "M20 18.5A2.5 2.5 0 1 1 15 18.5A2.5 2.5 0 1 1 20 18.5Z",
    "M8.7 10.7L15.3 6.8M8.7 13.3L15.3 17.2",
  ),
  // Both thumbs are closed shapes, so a pressed rating can be drawn solid.
  ThumbUp: line(
    "M3.5 10.5H7V20.5H3.5Z",
    "M7 10.5L11 3.5Q13.8 3.5 13.5 6.5L13 9.5H18.5Q21 9.5 20.5 12L19 19Q18.6 20.5 17 20.5H7Z",
  ),
  ThumbDown: line(
    "M3.5 13.5H7V3.5H3.5Z",
    "M7 13.5L11 20.5Q13.8 20.5 13.5 17.5L13 14.5H18.5Q21 14.5 20.5 12L19 5Q18.6 3.5 17 3.5H7Z",
  ),
  ChevronRight: line("M9 6L15 12L9 18"),
  ChevronDown: line("M6 9L12 15L18 9"),
  Check: line("M4.5 12L9.5 17L19.5 6.5"),
  Plus: line("M12 4.5V19.5M4.5 12H19.5"),
  Close: line("M5.5 5.5L18.5 18.5M18.5 5.5L5.5 18.5"),
  Search: marked(
    [
      "M16.5 10A6.5 6.5 0 1 1 3.5 10A6.5 6.5 0 1 1 16.5 10Z",
      "M15 15L20.5 20.5M7 10H13",
    ],
    "M9.2 6.8H10.8V8.4H9.2Z",
  ),
  Upload: line(
    "M12 15.5V3.5M7.5 8L12 3.5L16.5 8",
    "M4 14V19A1.5 1.5 0 0 0 5.5 20.5H18.5A1.5 1.5 0 0 0 20 19V14M8 17.5H16",
  ),
  Receipt: marked(
    [
      "M5 3.5H15.5L19 7V20.5L15.5 18.5L12 20.5L8.5 18.5L5 20.5Z",
      "M15.5 3.5V7H19M8.5 9.5H15.5M8.5 13H12.5",
    ],
    "M14 12H16V14H14Z",
  ),
  Bank: marked(
    [
      "M3.5 8.5L12 3.5L20.5 8.5H3.5Z",
      "M5 12V17M9.5 12V17M14.5 12V17M19 12V17M3.5 20.5H20.5M5 18.5H19",
    ],
    "M10.9 6H13.1V8.2H10.9Z",
  ),
  Shield: line(
    "M12 3.5L20 6V12Q20 17.5 12 21Q4 17.5 4 12V6Z",
    "M8 11.5L11 14.5L16 9.5M9 18L12 19.5L15 18",
  ),
  Clock: marked(
    [
      "M20.5 12A8.5 8.5 0 1 1 3.5 12A8.5 8.5 0 1 1 20.5 12Z",
      "M12 7V12L16 14M5.5 12H6.5M17.5 12H18.5",
    ],
    "M11.2 17.5H12.8V19.1H11.2Z",
  ),
  Warning: marked(
    [
      "M10.6 4.5A1.6 1.6 0 0 1 13.4 4.5L21 18A1.6 1.6 0 0 1 19.6 20.5H4.4A1.6 1.6 0 0 1 3 18Z",
      "M12 9V13",
    ],
    "M11 16H13V18H11Z",
  ),
  Link: line(
    "M10 7L12.5 4.5A4.95 4.95 0 0 1 19.5 11.5L17 14",
    "M14 17L11.5 19.5A4.95 4.95 0 0 1 4.5 12.5L7 10",
    "M8.5 15.5L15.5 8.5",
  ),
  More: {
    viewBox: "0 0 24 24",
    fill: [
      {
        d: "M3.5 10.5H6.5V13.5H3.5ZM10.5 10.5H13.5V13.5H10.5ZM17.5 10.5H20.5V13.5H17.5Z",
      },
    ],
  },
  Menu: line("M4 6H20M4 12H15M4 18H20"),
  Settings: marked(
    ["M4 6.5H20M4 17.5H20M8 3.5V9.5M16 14.5V20.5", "M4 12H20"],
    "M6.5 5H9.5V8H6.5ZM14.5 16H17.5V19H14.5Z",
  ),
  File: marked(
    [
      "M5 3.5H14.5L19 8V19A1.5 1.5 0 0 1 17.5 20.5H5Z",
      "M14.5 3.5V8H19M8.5 12H15.5M8.5 15.5H13.5",
    ],
    "M3 3.5H4.5V20.5H3Z",
  ),
  Chart: marked(
    ["M4 4V20H21M8 15.5L12 11.5L15 13L20 6.5", "M8 18H10M13 18H15M18 18H20"],
    "M18.5 5H21.5V8H18.5Z",
  ),
  Mail: line(
    "M3.5 5H16.5L20.5 9V18.5H3.5Z",
    "M16.5 5V9H20.5M3.5 7L12 13L17 9M4 18L9 13M20 18L15 13",
  ),
  Refresh: line(
    "M20 9A8 8 0 0 0 6 6L3.5 8.5M3.5 4V8.5H8",
    "M4 15A8 8 0 0 0 18 18L20.5 15.5M16 15.5H20.5V20",
  ),
  Book: marked(
    [
      "M12 5.5Q8 3 3.5 4.5V19Q8 17.5 12 20Q16 17.5 20.5 19V4.5Q16 3 12 5.5Z",
      "M12 5.5V20M6.5 8H9M6.5 11H9M15 11H17.5M15 14H17.5",
    ],
    "M15 6.5H18V8.5H15Z",
  ),
  Filter: line(
    "M3.5 5H20.5M6.5 11.5H17.5M9.5 18H14.5",
    "M8 3.5V6.5M15.5 10V13M12 16.5V19.5",
  ),
  Calendar: marked(
    [
      "M4 5.5H16.5L20 9V20.5H4Z",
      "M4 10H20M8 3.5V7M15 3.5V7M8 14H10M14 14H16M8 17.5H10",
    ],
    "M14 16.5H16V18.5H14Z",
  ),
  Bell: line(
    "M5 16.5L7 13V9A5 5 0 0 1 17 9V13L19 16.5H5Z",
    "M10 20.5H14M12 3V4M8 18.5H16",
  ),
  Message: marked(
    ["M4 4H16L20 8V16.5H10L4 20.5Z", "M16 4V8H20M8 9H12M8 12.5H16"],
    "M14 8H16V10H14Z",
  ),
  Users: marked(
    [
      "M14.5 7A3 3 0 1 1 8.5 7A3 3 0 1 1 14.5 7Z",
      "M5 20V18Q5 13.5 11.5 13.5Q18 13.5 18 18V20M18 5Q22 6 20 10M20 14Q22 15.5 22 18.5",
    ],
    "M8 19H15V20.5H8Z",
  ),
  Package: line(
    "M3.5 7.5L12 3.5L20.5 7.5V17L12 21L3.5 17Z",
    "M3.5 7.5L12 11.5L20.5 7.5M12 11.5V21M8 5.5L16.5 9.5V13L19 11.8M6.5 13L9 14.2",
  ),
  Automation: marked(
    ["M4 7H10V13H4ZM14 11H20V17H14Z", "M10 10H14M7 13V19H17V17M7 7V4H17V11"],
    "M15.5 2.5H18.5V5.5H15.5Z",
  ),
};
