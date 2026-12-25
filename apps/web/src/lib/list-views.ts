//! What a list remembers on this device: the columns a person hid and the views
//! they saved, per workspace and per list. Sign-out removes all of it
//! (`clearWorkspace`), as it does the pinned and recent workspaces.

const PREFIX = "ledgermind.lists.";

export interface ListSort {
  column: string;
  direction: "ascending" | "descending";
}

export interface SavedView {
  name: string;
  /** The list's own filters and search, by name. */
  filters: Record<string, string>;
  sort: ListSort | null;
  hidden: string[];
}

export interface RememberedList {
  /** `null` until the person chooses columns: the list's own default shows. */
  hidden: string[] | null;
  views: SavedView[];
}

type Json = Record<string, unknown>;

const isRecord = (value: unknown): value is Json =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const texts = (value: unknown): string[] =>
  Array.isArray(value) ? value.filter((item): item is string => typeof item === "string") : [];

function sortOf(value: unknown): ListSort | null {
  if (!isRecord(value) || typeof value.column !== "string") return null;
  const { column, direction } = value;
  return direction === "ascending" || direction === "descending" ? { column, direction } : null;
}

function viewOf(value: unknown): SavedView[] {
  if (!isRecord(value) || typeof value.name !== "string" || !value.name) return [];
  const filters = isRecord(value.filters)
    ? Object.fromEntries(
        Object.entries(value.filters).filter(
          (entry): entry is [string, string] => typeof entry[1] === "string",
        ),
      )
    : {};
  return [{ name: value.name, filters, sort: sortOf(value.sort), hidden: texts(value.hidden) }];
}

function readAll(tenant: string): Json {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(PREFIX + tenant) ?? "{}");
    return isRecord(parsed) ? parsed : {};
  } catch {
    return {};
  }
}

export function readList(tenant: string, list: string): RememberedList {
  const stored = readAll(tenant)[list];
  if (!isRecord(stored)) return { hidden: null, views: [] };
  return {
    hidden: Array.isArray(stored.hidden) ? texts(stored.hidden) : null,
    views: Array.isArray(stored.views) ? stored.views.flatMap(viewOf) : [],
  };
}

export function writeList(tenant: string, list: string, next: RememberedList): void {
  try {
    localStorage.setItem(PREFIX + tenant, JSON.stringify({ ...readAll(tenant), [list]: next }));
  } catch {
    /* storage is unavailable: the choice lasts until the page is left */
  }
}

export function forgetListViews(): void {
  try {
    for (const key of Object.keys(localStorage)) {
      if (key.startsWith(PREFIX)) localStorage.removeItem(key);
    }
  } catch {
    /* ignore */
  }
}
