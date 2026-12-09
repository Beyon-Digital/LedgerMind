/**
 * LedgerMind's own icons, drawn on a 32 × 32 grid. Two tones in one colour:
 * `soft` is the body of the thing (a light fill), `line` its edges and detail
 * (2.4 round strokes) and `solid` the one or two marks that carry the meaning.
 */
export interface LedgerGlyph {
  soft?: string;
  line?: string;
  solid?: string;
}

const rect = (x: number, y: number, w: number, h: number, r: number) =>
  `M${x + r} ${y}h${w - 2 * r}a${r} ${r} 0 0 1 ${r} ${r}v${h - 2 * r}a${r} ${r} 0 0 1 ${-r} ${r}h${-(w - 2 * r)}a${r} ${r} 0 0 1 ${-r} ${-r}v${-(h - 2 * r)}a${r} ${r} 0 0 1 ${r} ${-r}Z`;
const dot = (cx: number, cy: number, r: number) =>
  `M${cx - r} ${cy}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0Z`;
const paper = "M8 4h11l7 7v14a3 3 0 0 1-3 3H8a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3Z";
const fold = "M19 4v5a2 2 0 0 0 2 2h5";
const slip = "M7 6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v22l-3-2-3 2-3-2-3 2-3-2-3 2Z";

export const ledgerGlyphs = {
  home: {
    soft: "M6 14l10-9 10 9v11a3 3 0 0 1-3 3H9a3 3 0 0 1-3-3Z",
    line: "M4 15 16 4l12 11M7 13v12a3 3 0 0 0 3 3h12a3 3 0 0 0 3-3V13",
    solid: rect(13, 19, 6, 9, 2),
  },
  inbox: {
    soft: "M4 18h7a5 5 0 0 0 10 0h7v6a4 4 0 0 1-4 4H8a4 4 0 0 1-4-4Z",
    line: "M4 18l4-11a3 3 0 0 1 3-2h10a3 3 0 0 1 3 2l4 11v6a4 4 0 0 1-4 4H8a4 4 0 0 1-4-4ZM4 18h7a5 5 0 0 0 10 0h7",
  },
  plus: { line: "M16 7v18M7 16h18" },
  new: { soft: dot(16, 16, 12), line: "M16 10v12M10 16h12" },
  ask: {
    soft: "M5 8a4 4 0 0 1 4-4h14a4 4 0 0 1 4 4v10a4 4 0 0 1-4 4H14l-7 6v-6a4 4 0 0 1-2-4Z",
    line: "M5 8a4 4 0 0 1 4-4h14a4 4 0 0 1 4 4v10a4 4 0 0 1-4 4H14l-7 6v-6a4 4 0 0 1-2-4Z",
    solid: "M16 7.5l1.7 4 4 1.7-4 1.7-1.7 4-1.7-4-4-1.7 4-1.7Z",
  },
  message: {
    soft: "M5 8a4 4 0 0 1 4-4h14a4 4 0 0 1 4 4v10a4 4 0 0 1-4 4H14l-7 6v-6a4 4 0 0 1-2-4Z",
    line: "M5 8a4 4 0 0 1 4-4h14a4 4 0 0 1 4 4v10a4 4 0 0 1-4 4H14l-7 6v-6a4 4 0 0 1-2-4ZM11 11h10M11 16h6",
  },
  menu: {
    soft: rect(4, 4, 10, 10, 4) + rect(18, 18, 10, 10, 4),
    line:
      rect(4, 4, 10, 10, 4) +
      rect(18, 4, 10, 10, 5) +
      rect(4, 18, 10, 10, 5) +
      rect(18, 18, 10, 10, 4),
  },
  "money-in": {
    soft: rect(4, 17, 24, 11, 4),
    line: "M5 18v6a4 4 0 0 0 4 4h14a4 4 0 0 0 4-4v-6M16 4v15M10 13l6 6 6-6",
    solid: dot(23, 23, 2),
  },
  "money-out": {
    soft: rect(4, 17, 24, 11, 4),
    line: "M5 18v6a4 4 0 0 0 4 4h14a4 4 0 0 0 4-4v-6M16 20V5M10 11l6-6 6 6",
    solid: dot(23, 23, 2),
  },
  document: { soft: paper, line: paper + fold + "M10 17h12M10 22h8" },
  documents: {
    soft: rect(9, 9, 18, 19, 3),
    line: rect(9, 9, 18, 19, 3) + "M5 22V7a3 3 0 0 1 3-3h13",
    solid: rect(13, 15, 10, 2.6, 1.3) + rect(13, 20, 7, 2.6, 1.3),
  },
  file: {
    soft: paper,
    line: paper + fold,
    solid: dot(12, 20, 2.2) + rect(16, 18.8, 7, 2.4, 1.2),
  },
  receipt: {
    soft: slip,
    line: slip + "M11 11h10M11 16h10",
    solid: dot(20, 21, 2),
  },
  expenses: {
    soft: slip,
    line: slip + "M11 11h10",
    solid:
      "M12 15h8v2.4h-2.6a4.6 4.6 0 0 1-3 3.2l4.4 4h-3.4l-4-3.800v-1.800h1.4a2.6 2.6 0 0 0 2.2-1.800H12Z",
  },
  tasks: {
    soft: rect(5, 5, 22, 23, 4),
    line:
      rect(5, 5, 22, 23, 4) +
      "M10 13l2.5 2.5L17 11M10 22l2.5 2.5L17 20M20 13h3M20 22h3",
  },
  wallet: {
    soft: rect(4, 9, 24, 19, 5),
    line: rect(4, 9, 24, 19, 5) + "M7 10l15-6a2 2 0 0 1 3 2v3",
    solid: rect(19, 15, 9, 7, 3.5),
  },
  payments: {
    soft: rect(3, 7, 26, 18, 4),
    line: rect(3, 7, 26, 18, 4) + "M3 13h26",
    solid: rect(7, 18, 8, 3, 1.5) + dot(23, 19.5, 2.2),
  },
  send: {
    soft: "M28 4 4 13l10 4 4 11Z",
    line: "M28 4 4 13l10 4 4 11ZM14 17l7-6",
  },
  refresh: {
    soft: dot(16, 16, 9),
    line: "M26 12A11 11 0 0 0 6 11M6 20a11 11 0 0 0 20 1M26 5v7h-7M6 27v-7h7",
  },
  projects: {
    soft: "M4 11h24v13a4 4 0 0 1-4 4H8a4 4 0 0 1-4-4Z",
    line: "M4 24V8a3 3 0 0 1 3-3h6l3 4h9a3 3 0 0 1 3 3v12a4 4 0 0 1-4 4H8a4 4 0 0 1-4-4Z",
    solid:
      rect(10, 19, 3, 5, 1.5) +
      rect(15, 16, 3, 8, 1.5) +
      rect(20, 13, 3, 11, 1.5),
  },
  procurement: {
    soft: "M8 9h20l-3 11H10Z",
    line: "M3 5h4l4 15h14l3-11H8",
    solid: dot(12, 26, 2.4) + dot(23, 26, 2.4),
  },
  bank: {
    soft: "M4 11 16 4l12 7Z",
    line: "M4 11 16 4l12 7ZM8 15v8M14 15v8M18 15v8M24 15v8M4 28h24",
    solid: dot(16, 8.5, 1.8),
  },
  banking: {
    soft: "M4 11 16 4l12 7Z",
    line: "M4 11 16 4l12 7ZM8 15v8M16 15v8M24 15v8M4 28h24",
  },
  filter: {
    soft: "M4 6h24l-9 11v10l-6-3v-7Z",
    line: "M4 6h24l-9 11v10l-6-3v-7Z",
  },
  link: {
    soft: rect(3, 12, 15, 10, 5),
    line: "M13 19a6 6 0 0 1 0-8.500l4-4a6 6 0 0 1 8.500 8.500l-2 2M19 13a6 6 0 0 1 0 8.500l-4 4A6 6 0 0 1 6.500 17l2-2",
  },
  package: {
    soft: "M5 10l11 6v13L5 23Z",
    line: "M16 3l11 7v13l-11 6-11-6V10ZM5 10l11 6 11-6M16 16v13M10.500 6.500l11 6.500",
  },
  inventory: {
    soft: rect(5, 12, 22, 16, 3),
    line: rect(3, 5, 26, 7, 2.5) + "M5 12v12a4 4 0 0 0 4 4h14a4 4 0 0 0 4-4V12",
    solid: rect(11, 17, 10, 3.6, 1.8),
  },
  workspace: {
    soft: "M4 13l12-8 12 8v15H4Z",
    line: "M4 28V13l12-8 12 8v15M2 28h28",
    solid: rect(10, 18, 12, 3, 1) + rect(10, 23, 12, 3, 1),
  },
  reports: {
    soft: rect(4, 4, 24, 24, 6),
    solid:
      rect(8, 17, 4, 7, 1.5) +
      rect(14, 12, 4, 12, 1.5) +
      rect(20, 8, 4, 16, 1.5),
    line: rect(4, 4, 24, 24, 6),
  },
  chart: {
    soft: "M16 4a12 12 0 1 0 12 12H16Z",
    line: "M16 4a12 12 0 1 0 12 12H16ZM21 3.500A12 12 0 0 1 28.500 11H21Z",
  },
  trend: {
    soft: "M4 24l8-9 6 5 10-12v20H4Z",
    line: "M4 22l8-9 6 5 10-12M21 6h7v7",
  },
  treasury: {
    soft: "M4 24l8-9 6 5 10-12v20H4Z",
    line: "M4 22l8-9 6 5 10-12M21 6h7v7M4 28h24",
  },
  group: {
    soft: "M16 3l13 7-13 7-13-7Z",
    line: "M16 3l13 7-13 7-13-7ZM3 16l13 7 13-7M3 22l13 7 13-7",
  },
  accounting: {
    soft: rect(5, 5, 8, 23, 2),
    line: rect(5, 5, 8, 23, 2) + rect(13, 9, 7, 19, 2) + "M22 10l5-1 3 18-5 1Z",
    solid: dot(9, 11, 2) + dot(16.5, 15, 1.7),
  },
  book: {
    soft: "M16 8c-3-3-8-3-12-2v19c4-1 9-1 12 2Z",
    line: "M16 8c-3-3-8-3-12-2v19c4-1 9-1 12 2 3-3 8-3 12-2V6c-4-1-9-1-12 2ZM16 8v19",
  },
  "close-period": {
    soft: rect(6, 14, 20, 14, 4),
    line: rect(6, 14, 20, 14, 4) + "M10 14v-4a6 6 0 0 1 12 0v4",
    solid: dot(16, 20, 2.6) + rect(14.8, 20, 2.4, 5, 1.2),
  },
  assets: {
    soft: rect(4, 5, 24, 16, 3),
    line: rect(4, 5, 24, 16, 3) + "M12 27h8M16 21v6",
    solid:
      rect(9, 14, 3, 3, 1) + rect(14.5, 11, 3, 6, 1) + rect(20, 9, 3, 8, 1),
  },
  tax: {
    soft: dot(16, 16, 12),
    line: "M11 21 21 11",
    solid: dot(12, 12, 3) + dot(20, 20, 3),
  },
  customers: {
    soft: dot(12, 10, 5) + "M3 27a9 9 0 0 1 18 0Z",
    line:
      dot(12, 10, 5) +
      "M3 27a9 9 0 0 1 18 0M21 6a5 5 0 0 1 0 9M24 19a9 9 0 0 1 5 8",
  },
  users: {
    soft: dot(16, 9, 5) + "M7 27a9 9 0 0 1 18 0Z",
    line: dot(16, 9, 5) + "M7 27a9 9 0 0 1 18 0",
    solid: dot(5, 14, 2.6) + dot(27, 14, 2.6),
  },
  vendors: {
    soft: "M6 14v14h20V14Z",
    line: "M6 15v13h20V15M4 12l3-7h18l3 7a4 4 0 0 1-8 1 4 4 0 0 1-8 0 4 4 0 0 1-8-1Z",
    solid: rect(12.5, 20, 7, 8, 2),
  },
  // A cog: eight teeth around a hub, so it reads as settings at a glance.
  settings: {
    soft: "M13.52 6.73L13.97 3.16L18.03 3.16L18.48 6.73A9.6 9.6 0 0 1 20.80 7.69L23.64 5.48L26.52 8.36L24.31 11.20A9.6 9.6 0 0 1 25.27 13.52L28.84 13.97L28.84 18.03L25.27 18.48A9.6 9.6 0 0 1 24.31 20.80L26.52 23.64L23.64 26.52L20.80 24.31A9.6 9.6 0 0 1 18.48 25.27L18.03 28.84L13.97 28.84L13.52 25.27A9.6 9.6 0 0 1 11.20 24.31L8.36 26.52L5.48 23.64L7.69 20.80A9.6 9.6 0 0 1 6.73 18.48L3.16 18.03L3.16 13.97L6.73 13.52A9.6 9.6 0 0 1 7.69 11.20L5.48 8.36L8.36 5.48L11.20 7.69A9.6 9.6 0 0 1 13.52 6.73Z",
    line:
      "M13.52 6.73L13.97 3.16L18.03 3.16L18.48 6.73A9.6 9.6 0 0 1 20.80 7.69L23.64 5.48L26.52 8.36L24.31 11.20A9.6 9.6 0 0 1 25.27 13.52L28.84 13.97L28.84 18.03L25.27 18.48A9.6 9.6 0 0 1 24.31 20.80L26.52 23.64L23.64 26.52L20.80 24.31A9.6 9.6 0 0 1 18.48 25.27L18.03 28.84L13.97 28.84L13.52 25.27A9.6 9.6 0 0 1 11.20 24.31L8.36 26.52L5.48 23.64L7.69 20.80A9.6 9.6 0 0 1 6.73 18.48L3.16 18.03L3.16 13.97L6.73 13.52A9.6 9.6 0 0 1 7.69 11.20L5.48 8.36L8.36 5.48L11.20 7.69A9.6 9.6 0 0 1 13.52 6.73Z" +
      dot(16, 16, 4.5),
  },
  shield: {
    soft: "M16 3l11 4v8c0 7-4.500 11.500-11 14-6.500-2.500-11-7-11-14V7Z",
    line: "M16 3l11 4v8c0 7-4.500 11.500-11 14-6.500-2.500-11-7-11-14V7ZM11 15.500l3.500 3.500 6.500-7",
  },
  sparkles: {
    soft: "M13 5l3 8 8 3-8 3-3 8-3-8-8-3 8-3Z",
    line: "M13 5l3 8 8 3-8 3-3 8-3-8-8-3 8-3Z",
    solid:
      "M25 3l1.300 3.200L29.500 7.500l-3.200 1.300L25 12l-1.300-3.200-3.200-1.300 3.200-1.300Z" +
      dot(26, 25, 2.2),
  },
  automation: {
    soft: "M18 3 6 18h9l-1 11 12-15h-9Z",
    line: "M18 3 6 18h9l-1 11 12-15h-9Z",
  },
  mail: {
    soft: rect(3, 7, 26, 19, 5),
    line: rect(3, 7, 26, 19, 5) + "M5 10l11 9 11-9",
  },
  audit: {
    soft: rect(5, 6, 18, 22, 4),
    line:
      "M23 12v-2a4 4 0 0 0-4-4h-1M10 6H9a4 4 0 0 0-4 4v14a4 4 0 0 0 4 4h5" +
      rect(10, 3, 8, 6, 2) +
      dot(21, 20, 5.5) +
      "M25 24l4 4",
    solid: rect(9, 13, 7, 2.4, 1.2),
  },
  arrow: { soft: dot(16, 16, 12), line: "M8 12h16l-5-5M24 20H8l5 5" },
  search: { soft: dot(14, 14, 9), line: dot(14, 14, 9) + "M21 21l7 7" },
  calendar: {
    soft: "M5 12h22v12a4 4 0 0 1-4 4H9a4 4 0 0 1-4-4Z",
    line: rect(5, 6, 22, 22, 5) + "M5 13h22M11 3v6M21 3v6",
    solid: rect(18, 18, 5, 5, 1.5),
  },
  clock: { soft: dot(16, 16, 12), line: dot(16, 16, 12) + "M16 9v7l5 3" },
  upload: {
    soft: rect(5, 18, 22, 10, 4),
    line: "M5 19v5a4 4 0 0 0 4 4h14a4 4 0 0 0 4-4v-5M16 21V4M10 10l6-6 6 6",
  },
  share: {
    soft: rect(6, 13, 20, 15, 4),
    line: "M10 13H9a3 3 0 0 0-3 3v9a3 3 0 0 0 3 3h14a3 3 0 0 0 3-3v-9a3 3 0 0 0-3-3h-1M16 19V4M11 9l5-5 5 5",
  },
  copy: {
    soft: rect(10, 10, 18, 18, 4),
    line:
      rect(10, 10, 18, 18, 4) +
      "M6 22a3 3 0 0 1-2-3V8a4 4 0 0 1 4-4h11a3 3 0 0 1 3 2",
  },
  attachment: {
    line: "M25 15 15 25a6.500 6.500 0 0 1-9-9L17 5a4.500 4.500 0 0 1 6.500 6.500l-11 11a2.200 2.200 0 0 1-3-3L19 10",
  },
  check: { line: "M6 17l7 7L26 9" },
  success: {
    soft: dot(16, 16, 12),
    line: dot(16, 16, 12) + "M10 16.500l4 4 8-9",
  },
  warning: {
    soft: "M16 4 29 27H3Z",
    line: "M16 4 29 27H3ZM16 12v7",
    solid: dot(16, 23, 1.8),
  },
  error: {
    soft: dot(16, 16, 12),
    line: dot(16, 16, 12) + "M16 9v9",
    solid: dot(16, 22.5, 1.8),
  },
  info: {
    soft: dot(16, 16, 12),
    line: dot(16, 16, 12) + "M16 15v8",
    solid: dot(16, 10.5, 1.8),
  },
  close: { line: "M8 8l16 16M24 8 8 24" },
  back: { line: "M20 6 10 16l10 10" },
  chevron: { line: "M12 6l10 10-10 10" },
  "chevron-down": { line: "M6 12l10 10 10-10" },
  "arrow-up-right": { line: "M9 23 23 9M11 9h12v12" },
  more: { solid: dot(7, 16, 2.6) + dot(16, 16, 2.6) + dot(25, 16, 2.6) },
  bell: {
    soft: "M8 21v-8a8 8 0 0 1 16 0v8l3 3H5Z",
    line: "M8 21v-8a8 8 0 0 1 16 0v8l3 3H5ZM13 28h6",
  },
  "thumb-up": {
    soft: rect(4, 14, 6, 14, 2),
    line:
      rect(4, 14, 6, 14, 2) +
      "M10 15l6-11a3 3 0 0 1 4 4l-2 5h7a3 3 0 0 1 3 4l-3 9a3 3 0 0 1-3 2H10",
  },
  "thumb-down": {
    soft: rect(4, 4, 6, 14, 2),
    line:
      rect(4, 4, 6, 14, 2) +
      "M10 17l6 11a3 3 0 0 0 4-4l-2-5h7a3 3 0 0 0 3-4l-3-9a3 3 0 0 0-3-2H10",
  },
  tool: {
    soft: dot(21, 11, 7),
    line: "M27 8l-5 5-4-4 5-5a7 7 0 0 0-9 9L5 22a3.500 3.500 0 0 0 5 5l9-9a7 7 0 0 0 8-10Z",
  },
  image: {
    soft: "M5 24l7-8 6 6 4-4 5 6v1a3 3 0 0 1-3 3H8a3 3 0 0 1-3-3Z",
    line: rect(4, 5, 24, 23, 5) + "M5 24l7-8 6 6 4-4 6 7",
    solid: dot(21, 11, 2.6),
  },
  forward: { line: "M6 16h19M17 8l8 8-8 8" },
  flame: {
    soft: "M16 3c1 6 9 8 9 17a9 9 0 0 1-18 0c0-4 2-7 4-9 0 3 1 4 3 5-1-5 0-9 2-13Z",
    line: "M16 3c1 6 9 8 9 17a9 9 0 0 1-18 0c0-4 2-7 4-9 0 3 1 4 3 5-1-5 0-9 2-13Z",
    solid: "M16 19c2 2 4 3 4 6a4 4 0 0 1-8 0c0-3 2-4 4-6Z",
  },
  download: {
    soft: rect(5, 18, 22, 10, 4),
    line: "M5 19v5a4 4 0 0 0 4 4h14a4 4 0 0 0 4-4v-5M16 4v17M10 15l6 6 6-6",
  },
  edit: {
    soft: "M21 5a3.5 3.5 0 0 1 6 5L12 25l-7 2 2-7Z",
    line: "M21 5a3.5 3.5 0 0 1 6 5L12 25l-7 2 2-7ZM18 8l6 6",
  },
  trash: {
    soft: "M8 10h16l-1.2 15a3 3 0 0 1-3 3h-7.6a3 3 0 0 1-3-3Z",
    line: "M5 9h22M12 9V6a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v3M8 10l1.2 15a3 3 0 0 0 3 3h7.6a3 3 0 0 0 3-3L24 10M13 15v7M19 15v7",
  },
  undo: { line: "M11 6l-6 6 6 6M5 12h14a8 8 0 0 1 0 16h-6" },
  ban: { soft: dot(16, 16, 12), line: dot(16, 16, 12) + "M7.5 7.5l17 17" },
  cancel: {
    soft: dot(16, 16, 12),
    line: dot(16, 16, 12) + "M11.5 11.5l9 9M20.5 11.5l-9 9",
  },
  "file-plus": { soft: paper, line: paper + fold + "M15.5 15v9M11 19.5h9" },
  "user-plus": {
    soft: dot(12, 10, 5) + "M3 27a9 9 0 0 1 18 0Z",
    line: dot(12, 10, 5) + "M3 27a9 9 0 0 1 18 0M25 9v10M20 14h10",
  },
  printer: {
    soft: rect(4, 11, 24, 12, 4),
    line:
      "M9 11V4h14v7M9 23H7a3 3 0 0 1-3-3v-5a4 4 0 0 1 4-4h16a4 4 0 0 1 4 4v5a3 3 0 0 1-3 3h-2" +
      rect(9, 19, 14, 9, 2),
    solid: dot(23, 15.5, 1.6),
  },
  history: {
    soft: dot(17, 16, 11),
    line: "M6 12a11.5 11.5 0 1 1 0 8M5 5v7h7M17 10v6l4 3",
  },
  logout: {
    soft: rect(4, 4, 13, 24, 4),
    line: "M17 8V7a3 3 0 0 0-3-3H7a3 3 0 0 0-3 3v18a3 3 0 0 0 3 3h7a3 3 0 0 0 3-3v-1M12 16h16M22 10l6 6-6 6",
  },
  truck: {
    soft: rect(3, 7, 17, 15, 3),
    line: rect(3, 7, 17, 15, 3) + "M20 12h5l4 5v5h-3",
    solid: dot(9, 24, 3) + dot(22, 24, 3),
  },
  archive: {
    soft: "M6 11h20v13a4 4 0 0 1-4 4H10a4 4 0 0 1-4-4Z",
    line:
      rect(4, 4, 24, 7, 2.5) +
      "M6 11v13a4 4 0 0 0 4 4h12a4 4 0 0 0 4-4V11M16 15v8M12.5 19.5 16 23l3.5-3.5",
  },
  minus: { line: "M7 16h18" },
} satisfies Record<string, LedgerGlyph>;

export type LedgerGlyphName = keyof typeof ledgerGlyphs;
