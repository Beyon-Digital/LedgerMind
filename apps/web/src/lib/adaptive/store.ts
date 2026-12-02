//! What this browser has learned about one workspace: which screens the person
//! goes to, and counts taken from the data those screens loaded. It holds screen
//! addresses with record ids removed and whole numbers only: no names, amounts or
//! document contents. It never leaves the device and goes at sign-out.

const PREFIX = "lm.adaptive.v1:";
const MAX_VISITS = 400;
const MAX_AGE_MS = 120 * 24 * 60 * 60 * 1000;

/** Counts read from loaded data. A missing one means "not seen yet", not zero. */
export const FACT_NAMES = [
  "needsYou",
  "overdueReceivables",
  "billsDue",
  "expectedBills",
  "expectedStatements",
  "periodEnding",
  "receivables",
  "payables",
  "postings",
  "billsToReview",
  "documents",
  "bankAccounts",
  "customers",
  "vendors",
  "approvalsRequested",
  "taxRegistrations",
] as const;

export type FactName = (typeof FACT_NAMES)[number];
export type Facts = Partial<Record<FactName, number>>;

/** One move: where the person went (or what they chose), from where, and when. */
export interface Visit {
  to: string;
  from: string;
  at: number;
}

export interface Memory {
  visits: Visit[];
  facts: Facts;
}

const EMPTY: Memory = { visits: [], facts: {} };

const cache = new Map<string, Memory>();
const listeners = new Set<() => void>();

function parse(raw: string | null): Memory {
  if (!raw) return EMPTY;
  const value = JSON.parse(raw) as Partial<Memory> | null;
  const visits = Array.isArray(value?.visits)
    ? value.visits.filter(
        (visit): visit is Visit =>
          typeof visit?.to === "string" &&
          typeof visit.from === "string" &&
          typeof visit.at === "number",
      )
    : [];
  const facts: Facts = {};
  for (const name of FACT_NAMES) {
    const count = value?.facts?.[name];
    if (typeof count === "number" && Number.isFinite(count)) facts[name] = count;
  }
  return { visits, facts };
}

export function readMemory(tenant: string): Memory {
  const held = cache.get(tenant);
  if (held) return held;
  let memory = EMPTY;
  try {
    memory = parse(window.localStorage.getItem(PREFIX + tenant));
  } catch {
    // Storage that cannot be read or holds something else starts afresh.
  }
  cache.set(tenant, memory);
  return memory;
}

function write(tenant: string, memory: Memory): void {
  cache.set(tenant, memory);
  try {
    window.localStorage.setItem(PREFIX + tenant, JSON.stringify(memory));
  } catch {
    // A full or blocked store only means this is not remembered after a reload.
  }
}

function changed(): void {
  for (const listener of listeners) listener();
}

export function subscribeMemory(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Remember a move. Listeners are not told: suggestions already on screen stay
 * where they are, and the next screen reads the new habit. */
export function recordVisit(tenant: string, to: string, from: string, at = Date.now()): void {
  const memory = readMemory(tenant);
  const visits = [...memory.visits, { to, from, at }]
    .filter((visit) => at - visit.at <= MAX_AGE_MS)
    .slice(-MAX_VISITS);
  write(tenant, { ...memory, visits });
}

export function recordFacts(tenant: string, facts: Facts): void {
  const memory = readMemory(tenant);
  const differs = Object.entries(facts).some(
    ([name, count]) => memory.facts[name as FactName] !== count,
  );
  if (!differs) return;
  write(tenant, { ...memory, facts: { ...memory.facts, ...facts } });
  changed();
}

/** Sign-out: nothing learned about any workspace stays behind. */
export function forgetEverything(): void {
  cache.clear();
  try {
    for (const key of Object.keys(window.localStorage)) {
      if (key.startsWith(PREFIX)) window.localStorage.removeItem(key);
    }
  } catch {
    // Nothing readable means nothing stored.
  }
  changed();
}
