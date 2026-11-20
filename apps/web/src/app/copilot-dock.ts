//! The docked Copilot panel's pure model (requirements 7.1 and 7.3): when it
//! docks, how wide it may be, what state survives, and what is remembered.
//!
//! At 1280px and wider the shell docks Copilot as a side panel that reserves
//! content width and stays open across navigation. Below 1280px opening Copilot
//! navigates to the full-page Copilot. Nothing here touches the DOM except the
//! storage helpers, which wrap every access in try/catch because storage can be
//! blocked, full or absent (a private window, a preview, a thumbnail capture).

import { BREAKPOINTS } from "./viewport";

export type PanelMode = "docked" | "page";

/** Docked iff the viewport is at least 1280px wide. */
export function panelMode(width: number): PanelMode {
  return width >= BREAKPOINTS.xl ? "docked" : "page";
}

export const PANEL_MIN = 360;
export const PANEL_MAX = 560;
export const PANEL_DEFAULT = 420;
/** One arrow key press moves the divider by this many pixels. */
export const PANEL_STEP = 16;

/** The sidebar and the least room the page keeps beside the panel. */
const SIDEBAR_WIDTH = 260;
const CONTENT_MIN = 480;

/** The widest the panel may be at this viewport: never over 560px, and never so
 * wide that the page beside the sidebar drops under 480px. */
export function panelMaxWidth(viewport: number): number {
  return Math.max(PANEL_MIN, Math.min(PANEL_MAX, viewport - SIDEBAR_WIDTH - CONTENT_MIN));
}

/** A width between 360px and the viewport's maximum, whole pixels. */
export function clampPanelWidth(width: number, viewport: number): number {
  const finite = Number.isFinite(width) ? Math.round(width) : PANEL_DEFAULT;
  return Math.min(panelMaxWidth(viewport), Math.max(PANEL_MIN, finite));
}

/** What the shell keeps about the panel. The open state, the width and the
 * thread being read all survive navigation, because the shell outlives routes. */
export interface PanelState {
  open: boolean;
  width: number;
  /** The conversation the panel shows; `null` is a new chat. */
  conversationId: string | null;
}

export type PanelAction =
  | { type: "open" }
  | { type: "close" }
  | { type: "toggle" }
  | { type: "resize"; width: number; viewport: number }
  | { type: "conversation"; id: string | null };

export function panelReducer(state: PanelState, action: PanelAction): PanelState {
  switch (action.type) {
    case "open":
      return { ...state, open: true };
    case "close":
      return { ...state, open: false };
    case "toggle":
      return { ...state, open: !state.open };
    case "resize":
      return { ...state, width: clampPanelWidth(action.width, action.viewport) };
    case "conversation":
      return { ...state, conversationId: action.id };
  }
}

const STORAGE_KEY = "lm.copilot-panel";

export interface PanelPrefs {
  open: boolean;
  width: number;
}

export const DEFAULT_PREFS: PanelPrefs = { open: false, width: PANEL_DEFAULT };

/** The remembered open state and width, or the defaults when storage is empty,
 * unreadable or holds something else. */
export function loadPanelPrefs(storage?: Pick<Storage, "getItem">): PanelPrefs {
  try {
    const raw = (storage ?? window.localStorage).getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_PREFS;
    const value: unknown = JSON.parse(raw);
    if (typeof value !== "object" || value === null) return DEFAULT_PREFS;
    const { open, width } = value as Record<string, unknown>;
    return {
      open: open === true,
      width:
        typeof width === "number" && Number.isFinite(width)
          ? Math.min(PANEL_MAX, Math.max(PANEL_MIN, Math.round(width)))
          : PANEL_DEFAULT,
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

/** Remember the open state and width for this viewer only. Failure is silent:
 * the panel works the same without it. */
export function savePanelPrefs(prefs: PanelPrefs, storage?: Pick<Storage, "setItem">): void {
  try {
    (storage ?? window.localStorage).setItem(STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    // Storage is a convenience only.
  }
}
