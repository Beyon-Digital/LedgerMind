//! Each chat keeps its mode. A returning chat opens in the mode its latest run
//! used, unless the person picked another since and has not sent anything yet.

import type { RunMode } from "../../lib/copilot-api";

export interface SavedMode {
  mode: RunMode;
  /** The latest run when the mode was saved; a newer run outdates it. */
  afterRun: string | null;
}

/** A new chat opens as the agent, which can look things up and prepare changes. */
export const DEFAULT_MODE: RunMode = "act";

const key = (tenant: string, conversationId: string) =>
  `lm.copilot.mode:${tenant}:${conversationId}`;

const MODES: readonly string[] = ["ask", "analyze", "act"];

export function readMode(tenant: string, conversationId: string | null): SavedMode | null {
  if (!conversationId) return null;
  try {
    const saved = JSON.parse(
      window.localStorage.getItem(key(tenant, conversationId)) ?? "null",
    ) as Partial<SavedMode> | null;
    return saved && MODES.includes(saved.mode as string)
      ? { mode: saved.mode as RunMode, afterRun: saved.afterRun ?? null }
      : null;
  } catch {
    return null;
  }
}

export function saveMode(tenant: string, conversationId: string, saved: SavedMode): void {
  try {
    window.localStorage.setItem(key(tenant, conversationId), JSON.stringify(saved));
  } catch {
    // Without storage the latest run still says which mode the chat was in.
  }
}
