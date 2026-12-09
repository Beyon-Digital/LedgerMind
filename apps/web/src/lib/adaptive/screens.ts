//! Which screens suggest actions, and how a screen is remembered. Only Home
//! suggests: everywhere else the next step is the page's own, or "+ New".

import type { Area } from "./actions";

export interface Screen {
  /** `null` suggests from everywhere. */
  area: Area | null;
  /** Actions the page already offers as its own buttons. */
  owned?: string[];
}

export const SCREENS: Record<string, Screen> = {
  "/app/home": { area: null },
};

/** The address as it is remembered: record ids become `:id`, so a habit is about
 * a kind of screen and no record is written down. */
export function screenKey(path: string): string {
  return path
    .split("/")
    .map((part) => (/\d/.test(part) ? ":id" : part))
    .join("/");
}
