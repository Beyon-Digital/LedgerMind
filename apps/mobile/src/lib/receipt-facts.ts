//! The supplier's invoice as a receipt states it, from the words read off its
//! photo. Only what is plain is taken: two GSTINs that could be the supplier's,
//! or two dates, are left for the person to say.

import { tidyGstin, validGstin } from "./gstin";
import type { Supplier } from "./purchase-facts";

const MONTHS = "jan feb mar apr may jun jul aug sep oct nov dec".split(" ");

/** A day that exists, as `YYYY-MM-DD`. India writes the day first. */
function iso(year: number, month: number, day: number): string | null {
  const full = year < 100 ? 2000 + year : year;
  const date = new Date(Date.UTC(full, month - 1, day));
  return date.getUTCMonth() === month - 1 && date.getUTCDate() === day
    ? date.toISOString().slice(0, 10)
    : null;
}

const DATE =
  /(\d{4})-(\d{2})-(\d{2})|\b(\d{1,2})[-/. ](\d{1,2})[-/.](\d{4}|\d{2})\b|\b(\d{1,2})[-/. ]?([A-Za-z]{3})[a-z]*[-/., ]*(\d{4}|\d{2})\b/g;

function datesIn(text: string, by: string): string[] {
  const found = [...text.matchAll(DATE)].map((m) =>
    m[1]
      ? iso(+m[1], +m[2]!, +m[3]!)
      : m[4]
        ? iso(+m[6]!, +m[5]!, +m[4])
        : iso(+m[9]!, MONTHS.indexOf(m[8]!.toLowerCase()) + 1, +m[7]!),
  );
  return [...new Set(found.filter((day): day is string => !!day && day <= by))];
}

const NUMBER =
  /(?:tax\s*)?(?:invoice|bill|receipt)\s*(?:number|no|num|#)\s*[.:#-]*\s*([A-Z0-9][A-Z0-9/_.-]{0,60})/gi;
const DATED =
  /(?:invoice|bill|receipt)?\s*(?:date|dt)\s*[.:]*\s*([^\n]{6,20})/gi;

const only = <T>(found: readonly T[]): T | undefined =>
  found.length === 1 ? found[0] : undefined;

export function receiptFacts(
  text: string,
  about: {
    /** The workspace's own GSTINs, which a receipt may also carry. */
    own: readonly string[];
    /** Nothing was invoiced after this day. */
    by: string;
  },
): Partial<Supplier> {
  const own = new Set(about.own.map(tidyGstin));
  const gstin = only([
    ...new Set(
      (text.toUpperCase().match(/\b\d{2}[A-Z0-9]{13}\b/g) ?? []).filter(
        (each) => validGstin(each) && !own.has(each),
      ),
    ),
  ]);
  // "Invoice No. Date" is two headings, not a number.
  const number = only([
    ...new Set(
      [...text.matchAll(NUMBER)]
        .map((m) => m[1]!.replace(/[.\-/_]+$/, ""))
        .filter((each) => /\d/.test(each)),
    ),
  ]);
  const labelled = [...text.matchAll(DATED)].flatMap((m) =>
    datesIn(m[1]!, about.by).slice(0, 1),
  );
  const date = only([...new Set(labelled)]) ?? only(datesIn(text, about.by));
  return {
    ...(gstin ? { gstin } : {}),
    ...(number ? { number } : {}),
    ...(date ? { date } : {}),
  };
}

/** What was read goes where nothing was typed, and replaces what an earlier
 * receipt filled in. What a person wrote stays. */
export function fillSupplier(
  now: Supplier,
  read: Partial<Supplier>,
  before: Partial<Supplier> = {},
): Supplier {
  const fill = (part: keyof Supplier) =>
    !now[part] || now[part] === before[part] ? (read[part] ?? "") : now[part];
  return {
    gstin: fill("gstin"),
    number: fill("number"),
    date: fill("date"),
  };
}
