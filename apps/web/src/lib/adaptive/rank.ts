//! Ranking: what the data says matters now, plus what the person tends to do.
//! Whatever clears the bar is shown, which may be nothing, but never more than
//! four: the strongest stay in view and the rest wait under "More".

import { HAND_DOCUMENT, type Action, type Area } from "./actions";
import type { Facts, Visit } from "./store";

/** The score an action needs to be shown rather than kept under "More". */
export const SHOW_AT = 1.5;

/** The most suggestions in view at once; the rest go under "More". */
export const MAX_SHOWN = 4;

const DAY = 24 * 60 * 60 * 1000;
const decayed = (age: number, halfLifeDays: number): number =>
  0.5 ** (Math.max(age, 0) / (halfLifeDays * DAY));

/** What a person's own moves say about one target, from the screen they are on:
 * how often and how recently, whether it falls on this weekday or this day of
 * the month, and whether it usually follows this screen. */
export function habitScore(visits: Visit[], target: string, screen: string, now: number): number {
  const today = new Date(now);
  let often = 0;
  let weekday = 0;
  let monthDay = 0;
  let after = 0;
  for (const visit of visits) {
    if (visit.to !== target) continue;
    const age = now - visit.at;
    const date = new Date(visit.at);
    often += decayed(age, 14);
    if (age > 5 * DAY && date.getDay() === today.getDay()) weekday += decayed(age, 56);
    if (age > 20 * DAY && Math.abs(date.getDate() - today.getDate()) <= 1) {
      monthDay += decayed(age, 90);
    }
    if (visit.from === screen) after += decayed(age, 14);
  }
  return (
    Math.min(often * 0.5, 3) +
    Math.min(weekday * 0.5, 1.5) +
    Math.min(monthDay, 2) +
    Math.min(after * 0.75, 2)
  );
}

export interface Suggestion {
  action: Action;
  score: number;
  /** The data count behind it, shown as a badge. */
  count?: number;
}

export interface Suggestions {
  shown: Suggestion[];
  more: Suggestion[];
}

export interface RankInput {
  actions: Action[];
  /** The current screen, as remembered (record ids removed). */
  screen: string;
  /** `null` on screens that may suggest anything (Home, Tasks, More tools). */
  area: Area | null;
  /** Ids the screen already offers as its own buttons. */
  owned: readonly string[];
  facts: Facts;
  visits: Visit[];
  /** Operations the person may not run. */
  denied: ReadonlySet<string>;
  now: number;
}

/** An area covers its parts: Money includes money in, money out and bank. */
const COVERS: Partial<Record<Area, Area[]>> = {
  money: ["money", "in", "out", "bank", "documents"],
};

export function rank(input: RankInput): Suggestions {
  const areas = input.area ? (COVERS[input.area] ?? [input.area]) : null;
  const ranked = input.actions
    .filter((action) => action.href !== input.screen)
    .filter((action) => !input.owned.includes(action.id))
    .filter((action) => !action.operation || !input.denied.has(action.operation))
    .filter((action) => !areas || action.areas.some((area) => areas.includes(area)))
    .map((action) => {
      const data = action.signal?.(input.facts) ?? { score: 0 };
      const target = action.href ?? HAND_DOCUMENT;
      return {
        action,
        count: data.count,
        score: data.score + habitScore(input.visits, target, input.screen, input.now),
      };
    })
    .sort((a, b) => b.score - a.score);
  // Two actions that open the same screen are one suggestion: the stronger one.
  const seen = new Set<string>();
  const distinct = ranked.filter((item) => {
    const target = item.action.href ?? item.action.id;
    if (seen.has(target)) return false;
    seen.add(target);
    return true;
  });
  const strong = distinct.filter((item) => item.score >= SHOW_AT);
  return {
    shown: strong.slice(0, MAX_SHOWN),
    more: [...strong.slice(MAX_SHOWN), ...distinct.filter((item) => item.score < SHOW_AT)],
  };
}
