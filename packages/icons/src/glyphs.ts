/**
 * LedgerMind's original, hand-drawn icon artwork. A 24-unit canvas with an
 * inset safe area keeps strokes intact at small sizes on web and native.
 * Every mark inherits the surrounding text color, including in dark mode.
 */
export interface GlyphVector {
  d: string;
  strokeWidth?: number;
}
export interface Glyph {
  viewBox: string;
  stroke?: GlyphVector[];
  fill?: GlyphVector[];
}

const glyph = (...paths: string[]): Glyph => ({
  viewBox: "0 0 24 24",
  stroke: paths.map((d) => ({ d, strokeWidth: 1.7 })),
});

export const iconGlyphs: Record<string, Glyph> = {
  Home: glyph(
    "M3.5 10.2 12 3l8.5 7.2",
    "M5.5 9.2V20h13V9.2",
    "M9.2 20v-6.3h5.6V20",
  ),
  Inbox: glyph("M4 5h16l1 10v4H3v-4L4 5Z", "M3.4 14h5l1.3 2h4.6l1.3-2h5"),
  Wallet: glyph(
    "M4 7.5V6a2 2 0 0 1 2-2h11",
    "M4 7.5h14a2 2 0 0 1 2 2V19H6a2 2 0 0 1-2-2V7.5Z",
    "M20 11.5h-4a2 2 0 0 0 0 4h4",
    "M16 13.5h.1",
  ),
  Bank: glyph(
    "M3 9h18L12 4 3 9Z",
    "M5.5 10.5v6M9.8 10.5v6M14.2 10.5v6M18.5 10.5v6",
    "M3.5 19h17",
  ),
  Receipt: glyph(
    "M5 3.5h14v17l-2.3-1.5-2.3 1.5L12 19l-2.4 1.5L7.3 19 5 20.5v-17Z",
    "M8.5 8h7M8.5 11.5h7M8.5 15h4",
  ),
  Book: glyph(
    "M12 6.5c-2-1.8-5-2.2-8-1.5v13c3-.7 6-.3 8 1.5",
    "M12 6.5c2-1.8 5-2.2 8-1.5v13c-3-.7-6-.3-8 1.5V6.5Z",
    "M7 8.5h2M15 8.5h2",
  ),
  Chart: glyph("M4 19.5h16", "M6.5 16V12M11.5 16V6M16.5 16V9"),
  File: glyph("M6 3.5h8l4 4V20H6V3.5Z", "M14 3.5v4h4", "M9 12h6M9 15.5h6"),
  Settings: glyph(
    "M12 3.5v2M12 18.5v2M3.5 12h2M18.5 12h2M6 6l1.4 1.4M16.6 16.6 18 18M18 6l-1.4 1.4M7.4 16.6 6 18",
    "M15.4 12a3.4 3.4 0 1 1-6.8 0 3.4 3.4 0 0 1 6.8 0Z",
  ),
  Search: glyph(
    "M15.4 10a5.4 5.4 0 1 1-10.8 0 5.4 5.4 0 0 1 10.8 0ZM14 14l5.5 5.5",
  ),
  Plus: glyph("M12 5v14M5 12h14"),
  Filter: glyph("M4 6h16M7 12h10M10 18h4"),
  Calendar: glyph(
    "M5 5.5h14v14H5v-14ZM8 3.5v4M16 3.5v4M5 10h14",
    "M8.5 13h.1M12 13h.1M15.5 13h.1M8.5 16h.1M12 16h.1",
  ),
  More: glyph("M5 12h.1M12 12h.1M19 12h.1"),
  ChevronDown: glyph("m6.5 9 5.5 5.5L17.5 9"),
  Check: glyph("m5 12 4.5 4.5L19 7"),
  ArrowUpRight: glyph("M5 19 19 5M9 5h10v10"),
  Sparkles: glyph(
    "M10 3.5 11.8 8.2 16.5 10l-4.7 1.8L10 16.5l-1.8-4.7L3.5 10l4.7-1.8L10 3.5ZM18.5 14l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8.8-2.2Z",
  ),
  Bell: glyph("M5.5 17h13l-1.3-2V10a5.2 5.2 0 0 0-10.4 0v5l-1.3 2ZM10 20h4"),
  Close: glyph("M6 6l12 12M18 6 6 18"),
  Upload: glyph("M12 15V4M8 8l4-4 4 4", "M4.5 15.5v4h15v-4"),
  Menu: glyph("M4.5 7h15M4.5 12h15M4.5 17h15"),
  Message: glyph("M4 5h16v12H9l-5 3V5Z", "M8 9h8M8 13h5"),
  Users: glyph(
    "M11 9a3 3 0 1 1-6 0 3 3 0 0 1 6 0ZM3.5 19c.3-3.1 2-4.8 4.5-4.8s4.2 1.7 4.5 4.8",
    "M15 6.5a2.6 2.6 0 0 1 0 5.2M15 14.5c2.8.1 4.5 1.6 5 4.5",
  ),
  Package: glyph(
    "m12 3.5 8 4v9l-8 4-8-4v-9l8-4ZM4.5 7.8 12 12l7.5-4.2M12 12v8",
    "M8 5.5l8 4",
  ),
  Automation: glyph(
    "M7 5h10l-2.5-2.5M17 5l-2.5 2.5",
    "M17 19H7l2.5 2.5M7 19l2.5-2.5",
    "M7 9a5 5 0 0 0 0 6M17 15a5 5 0 0 0 0-6",
  ),
  ArrowLeft: glyph("M19 12H5M10 7l-5 5 5 5"),
  ChevronRight: glyph("m9 6.5 5.5 5.5L9 17.5"),
  Shield: glyph("M12 3.5 19 6v5.5c0 4-2.6 7-7 9-4.4-2-7-5-7-9V6l7-2.5Z"),
  Clock: glyph("M20 12a8 8 0 1 1-16 0 8 8 0 0 1 16 0ZM12 7.5v4.8l3 1.8"),
  Warning: glyph("M12 4 21 19H3L12 4ZM12 9v4.5M12 16.5h.1"),
  Link: glyph(
    "m9.5 14.5 5-5",
    "M8.5 16.5 7 18a3 3 0 0 1-4.2-4.2l3.3-3.3a3 3 0 0 1 4.2 0",
    "m15.5 7.5 1.5-1.5a3 3 0 1 1 4.2 4.2l-3.3 3.3a3 3 0 0 1-4.2 0",
  ),
  Mail: glyph("M4 6h16v12H4V6ZM4 7l8 6 8-6"),
  Refresh: glyph(
    "M19.5 10A7.5 7.5 0 0 0 6.7 6.7L5 8.5",
    "M5 4.5v4h4",
    "M4.5 14a7.5 7.5 0 0 0 12.8 3.3l1.7-1.8",
    "M19 19.5v-4h-4",
  ),
  Tasks: glyph(
    "M6 4h12v16H6V4ZM9 8h.1M11.5 8H15M9 12h.1M11.5 12H15M8.5 16l1 1 2-2M13 16h2",
  ),
  Copilot: glyph(
    "M4 5.5h16v11H9l-5 3v-14Z",
    "M12 7.5 13 10l2.5 1-2.5 1-1 2.5-1-2.5-2.5-1 2.5-1 1-2.5Z",
  ),
  Tax: glyph(
    "M6 3.5h9l3 3V20H6V3.5ZM15 3.5v3h3",
    "M9 9h6M9 16h.1M15 11h.1M14.5 12l-5 3",
  ),
  Tools: glyph("M4 4h6v6H4V4ZM14 4h6v6h-6V4ZM4 14h6v6H4v-6ZM14 14h6v6h-6v-6Z"),
  Workspace: glyph(
    "M3.5 20.5h17M5.5 20.5V6l6.5-2.5L18.5 6v14.5",
    "M9 8h.1M12 8h.1M15 8h.1M9 11h.1M12 11h.1M15 11h.1M10.5 20v-4h3v4",
  ),
  MoneyIn: glyph(
    "M4 14.5v4h16v-4",
    "M12 4v10M8.5 10.5 12 14l3.5-3.5",
    "M7.5 17h.1M16.5 17h.1",
  ),
  MoneyOut: glyph(
    "M4 14.5v4h16v-4",
    "M12 14V4M8.5 7.5 12 4l3.5 3.5",
    "M7.5 17h.1M16.5 17h.1",
  ),
  Payments: glyph("M3.5 7h17v11h-17V7ZM3.5 10.5h17", "M7 14.5h3M15 14.5h2"),
  Expenses: glyph(
    "M5 3.5h14v17l-2-1.5-2 1.5-3-1.5-3 1.5-2-1.5-2 1.5v-17Z",
    "M9 8h6M9 11h4M9 15h2",
  ),
  Accounting: glyph(
    "M5 4h14v16H5V4ZM8 4v16",
    "M11 8h5M11 11h5M11 14h5M11 17h3",
  ),
  ClosePeriod: glyph(
    "M5 5.5h14v14H5v-14ZM8 3.5v4M16 3.5v4M5 9.5h14",
    "m9 14 2 2 4-4",
  ),
  Reports: glyph(
    "M5 3.5h11l3 3V20H5V3.5ZM16 3.5v3h3",
    "M8 16v-3M11.5 16V9M15 16v-5",
  ),
  Procurement: glyph(
    "M4 6h3l1.5 8.5h8.5l2-6H7.5",
    "M9.5 19h.1M16 19h.1",
    "M13 4v4M11 6h4",
  ),
  Inventory: glyph(
    "M4 7.5 12 4l8 3.5v9L12 20l-8-3.5v-9ZM4 7.5 12 11l8-3.5M12 11v9",
    "M8 5.8l8 3.5",
  ),
  Projects: glyph("M4 6h5l2 2h9v11H4V6Z", "m8 14 2.5-2.5 2.5 2 3-3"),
  Assets: glyph("M4 19.5h16M6 17V8l6-3 6 3v9", "M9 17v-4h6v4M9 10h.1M15 10h.1"),
  Treasury: glyph("M4 18h16M5 14l4-4 3 2 5-6", "M14 6h3v3", "M5 6h3"),
  Group: glyph("M4 4h7v7H4V4ZM13 13h7v7h-7v-7ZM7.5 11v5.5H13M16.5 13V7.5H11"),
  Audit: glyph(
    "M5 3.5h10l3 3V12M15 3.5v3h3M5 3.5v16h7",
    "M9 9h5M9 12h3",
    "M19 16.5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0ZM18.5 18.5 21 21",
  ),
  Customers: glyph(
    "M12 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7ZM5 19c.4-3.4 2.9-5.5 7-5.5 1.3 0 2.5.2 3.5.7",
    "M16 18h5M18.5 15.5v5",
  ),
  Vendors: glyph(
    "M5 10v9h14v-9",
    "M4 10 5.5 5h13L20 10c0 1-.8 1.8-1.8 1.8s-1.8-.8-1.8-1.8c0 1-.8 1.8-1.8 1.8S12.8 11 12.8 10c0 1-.8 1.8-1.8 1.8S9.2 11 9.2 10c0 1-.8 1.8-1.8 1.8S5.6 11 5.6 10H4ZM9 19v-4h6v4",
  ),
  Documents: glyph(
    "M7 6V3.5h9l3 3V18h-2",
    "M4.5 6h8l3 3v11h-11V6ZM12.5 6v3h3M7.5 13h5M7.5 16h5",
  ),
  Info: glyph("M20 12a8 8 0 1 1-16 0 8 8 0 0 1 16 0ZM12 10.5v5M12 7.5h.1"),
  Success: glyph("M20 12a8 8 0 1 1-16 0 8 8 0 0 1 16 0ZM8.5 12l2.5 2.5 4.5-5"),
  Error: glyph("M20 12a8 8 0 1 1-16 0 8 8 0 0 1 16 0ZM12 7.5v5M12 16h.1"),
  Image: glyph(
    "M4 5h16v14H4V5ZM8.5 10a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3ZM4 16l4.5-4 3 2.5 3.5-3 5 4.5",
  ),
  Tool: glyph(
    "M14.5 4.5a4.5 4.5 0 0 0-5.8 5.8L4 15l-1 4 4-1 4.7-4.7a4.5 4.5 0 0 0 5.8-5.8l-3 3-2.5-.5-.5-2.5 3-3Z",
  ),
  Spinner: glyph("M12 4a8 8 0 1 1-8 8"),
  Artifact: glyph("M4 4h16v16H4V4ZM8 8h8M8 12h8M8 16h5"),
  Citation: glyph(
    "M8.5 8C6 9.5 5 11.5 5 15h4v-4H7.5M16 8c-2.5 1.5-3.5 3.5-3.5 7h4v-4H15",
  ),
  Attachment: glyph(
    "M9 12.5 14.5 7a3 3 0 0 1 4.2 4.2l-7 7a5 5 0 0 1-7.1-7.1l7-7",
    "M8 15.5l7-7",
  ),
  Send: glyph("M4 11 20 4l-6 16-2.5-6.5L4 11ZM11.5 13.5 20 4"),
  Copy: glyph("M8 8h11v12H8V8ZM16 8V4H4v12h4"),
  Star: glyph(
    "m12 3.5 2.5 5.2 5.7.8-4.1 4 .9 5.7-5-2.7-5 2.7.9-5.7-4.1-4 5.7-.8L12 3.5Z",
  ),
};
