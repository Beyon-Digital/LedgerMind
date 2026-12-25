//! How a person last chose to pay a vendor, per workspace, on this device.
//! Sign-out removes it (`clearWorkspace`), so it is never the next person's.

/** `file`: a payment run puts it in a bank file. `self`: the person pays it from
 * their bank and records it here. The app sends no money either way. */
export type PayWay = "file" | "self";

const PREFIX = "ledgermind.pay-way.";

export function lastPayWay(tenant: string): PayWay | null {
  try {
    const kept = localStorage.getItem(PREFIX + tenant);
    return kept === "file" || kept === "self" ? kept : null;
  } catch {
    return null;
  }
}

export function rememberPayWay(tenant: string, way: PayWay): void {
  try {
    localStorage.setItem(PREFIX + tenant, way);
  } catch {
    /* storage is unavailable: the choice lasts until the page is left */
  }
}

export function forgetPayWays(): void {
  try {
    for (const key of Object.keys(localStorage)) {
      if (key.startsWith(PREFIX)) localStorage.removeItem(key);
    }
  } catch {
    /* ignore */
  }
}
