/**
 * Width-aware `matchMedia` for jsdom. Supports `(max-width: Npx)` and `(min-width: Npx)`
 * joined by `and`. Call `setViewportWidth` before rendering.
 */
let width = 1280;

function matches(query: string): boolean {
  return query.split(/\s+and\s+/).every((part) => {
    const match = /\((max|min)-width:\s*(\d+(?:\.\d+)?)px\)/.exec(part);
    if (!match) return false;
    const limit = Number(match[2]);
    return match[1] === "max" ? width <= limit : width >= limit;
  });
}

export function setViewportWidth(next: number): void {
  width = next;
  Object.defineProperty(window, "innerWidth", { configurable: true, value: next });
}

export function installMatchMedia(): void {
  window.matchMedia = ((query: string) => ({
    get matches() {
      return matches(query);
    },
    media: query,
    onchange: null,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  })) as unknown as typeof window.matchMedia;
}
