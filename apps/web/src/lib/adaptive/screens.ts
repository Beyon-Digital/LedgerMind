//! Which screens suggest actions, and how a screen is remembered. Forms, reviews,
//! payment steps and record pages are not listed: there the next step is the
//! page's own, and learning must not move it.

import type { Area } from "./actions";

export interface Screen {
  /** `null` suggests from everywhere. */
  area: Area | null;
  /** Actions the page already offers as its own buttons. */
  owned?: string[];
}

export const SCREENS: Record<string, Screen> = {
  "/app/home": { area: null },
  "/app/tasks": { area: null, owned: ["review-needs"] },
  "/app/tools": { area: null },
  "/app/money": { area: "money", owned: ["new-invoice", "new-bill"] },
  "/app/money/incoming": { area: "in", owned: ["new-invoice", "record-receipt", "overdue"] },
  "/app/money/bills": { area: "out", owned: ["new-bill", "add-document", "review-bills"] },
  "/app/money/outgoing": { area: "out", owned: ["new-bill", "add-document", "review-bills"] },
  "/app/money/evidence": { area: "documents", owned: ["add-document"] },
  "/app/money/bank": { area: "bank", owned: ["import-statement", "open-bank-account"] },
  "/app/money/payments": { area: "out", owned: ["prepare-payment"] },
  "/app/tools/payments": { area: "out", owned: ["prepare-payment"] },
  "/app/tools/expenses": { area: "out", owned: ["new-claim"] },
  "/app/tools/customers": { area: "in", owned: ["add-customer"] },
  "/app/tools/vendors": { area: "out", owned: ["add-vendor"] },
  "/app/tools/sales": { area: "in" },
  "/app/tools/purchases": { area: "out" },
  "/app/tools/items": { area: "stock" },
  "/app/tools/inventory": { area: "stock" },
  "/app/tools/accounting": { area: "books" },
  "/app/tools/journal": { area: "books" },
  "/app/tools/reports": { area: "books" },
  "/app/tools/close": { area: "books" },
  "/app/tools/projects": { area: "books" },
  "/app/tools/assets": { area: "books" },
  "/app/tools/group": { area: "books" },
  "/app/tools/audit": { area: "books" },
  "/app/tools/treasury": { area: "bank" },
  "/app/tools/tax": { area: "tax" },
  "/app/tools/automations": { area: "ai", owned: ["automations"] },
};

/** The address as it is remembered: record ids become `:id`, so a habit is about
 * a kind of screen and no record is written down. */
export function screenKey(path: string): string {
  return path
    .split("/")
    .map((part) => (/\d/.test(part) ? ":id" : part))
    .join("/");
}
