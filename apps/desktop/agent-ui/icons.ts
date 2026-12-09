// LedgerMind's own icons and area colours (ADR-0017), drawn without React.
// Colour appears only on icon tiles, and the words beside a tile name it.

import { areas, type AreaName } from "../../../packages/design-tokens/src/areas.ts";
import {
  ledgerGlyphs,
  type LedgerGlyph,
  type LedgerGlyphName,
} from "../../../packages/icons/src/ledger-glyphs.ts";

export type TileKind = readonly [LedgerGlyphName, AreaName];

/** What each machine tool looks like on a step and on its approval card. */
const TOOL_TILES: Record<string, TileKind> = {
  machine_list_files: ["documents", "reports"],
  machine_read_file: ["document", "reports"],
  machine_write_file: ["edit", "reports"],
  machine_run_command: ["tool", "settings"],
  machine_browser_open: ["link", "banking"],
  machine_browser_snapshot: ["link", "banking"],
  machine_browser_click: ["link", "banking"],
  machine_browser_fill: ["link", "banking"],
  machine_browser_press: ["link", "banking"],
  machine_computer: ["image", "purchases"],
  machine_draft_schedule: ["calendar", "today"],
  machine_preview_import: ["users", "contacts"],
};

export function toolTile(tool: string): TileKind {
  return TOOL_TILES[tool] ?? ["tool", "settings"];
}

const SVG = "http://www.w3.org/2000/svg";

/** The same two tones as the web app's icons: a light body, lines and marks. */
export function icon(name: LedgerGlyphName, size = 20): SVGSVGElement {
  const glyph: LedgerGlyph = ledgerGlyphs[name];
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 32 32");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("glyph");
  const path = (d: string, attributes: Record<string, string>) => {
    const element = document.createElementNS(SVG, "path");
    element.setAttribute("d", d);
    for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value);
    svg.append(element);
  };
  if (glyph.soft) path(glyph.soft, { fill: "currentColor", "fill-opacity": "0.28" });
  if (glyph.line) {
    path(glyph.line, {
      stroke: "currentColor",
      "stroke-width": size < 20 ? "2.8" : "2.4",
      "stroke-linecap": "round",
      "stroke-linejoin": "round",
    });
  }
  if (glyph.solid) path(glyph.solid, { fill: "currentColor" });
  return svg;
}

export function tile([name, area]: TileKind, size: "sm" | "lg" = "sm"): HTMLSpanElement {
  const span = document.createElement("span");
  span.className = `tile ${size}`;
  span.setAttribute("aria-hidden", "true");
  const { from, to } = areas[area];
  // Set through the style object: the window's policy allows no style attributes.
  span.style.backgroundImage = `linear-gradient(135deg, ${from}, ${to})`;
  span.append(icon(name, size === "lg" ? 24 : 18));
  return span;
}

/** Fills the page's static `data-icon="name"` and `data-tile="name:area"`. */
export function decorate(root: ParentNode): void {
  for (const element of root.querySelectorAll<HTMLElement>("[data-icon]")) {
    element.prepend(icon(element.dataset.icon as LedgerGlyphName));
  }
  for (const element of root.querySelectorAll<HTMLElement>("[data-tile]")) {
    element.prepend(tile(element.dataset.tile!.split(":") as unknown as TileKind));
  }
}
