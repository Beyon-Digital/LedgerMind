/**
 * What day it is for the business, as `YYYY-MM-DD`: the default of every date a
 * person writes into the books and the "as of" of every read that needs one.
 *
 * `new Date().toISOString()` is the day in UTC, which in India is yesterday
 * until 05:30. The server dates by the workspace's own zone (`finance/clock.rs`),
 * and so does this.
 */
import { dayKey } from "./today";

type Zone = string | null | undefined;

let zoneOf: () => Zone = () => null;

/** Say where the open workspace's `accounting_timezone` is found. It is asked
 * each time, so a switch of workspace never leaves the last one's zone behind.
 * `null` forgets it. */
export function setBusinessZoneSource(source: (() => Zone) | null): void {
  zoneOf = source ?? (() => null);
}

const formats = new Map<string, Intl.DateTimeFormat | null>();

function format(zone: string): Intl.DateTimeFormat | null {
  let found = formats.get(zone);
  if (found === undefined) {
    try {
      found = new Intl.DateTimeFormat("en-US", {
        timeZone: zone,
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
      });
    } catch {
      // A zone this device does not know.
      found = null;
    }
    formats.set(zone, found);
  }
  return found;
}

/** The day it is in a zone; the device's own day for a zone it does not know. */
export function dayIn(zone: string, now: Date = new Date()): string {
  const parts = /(\d{2})\/(\d{2})\/(\d{4})/.exec(
    format(zone)?.format(now) ?? "",
  );
  return parts ? `${parts[3]}-${parts[1]}-${parts[2]}` : dayKey(now);
}

/** The day it is for the open workspace. Until its zone is known this is the
 * device's day. So is `UTC`: a workspace holds it when nobody gave a zone (every
 * desktop workspace of the first preview does), not because it was chosen. */
export function businessToday(now: Date = new Date()): string {
  const zone = zoneOf();
  return zone && zone !== "UTC" ? dayIn(zone, now) : dayKey(now);
}

/** The day it is in India, where GST dates fall whatever the workspace's zone. */
export function indiaToday(now: Date = new Date()): string {
  return new Date(now.getTime() + 330 * 60_000).toISOString().slice(0, 10);
}
