//! Query hooks over the standard-layout reads, tenant-scoped and keyed under the
//! roots that ledger and money-in writes already invalidate.

import { useQuery } from "@tanstack/react-query";

import { afterBook } from "./after-book";
import { usePrimaryBook } from "./finance";
import { getPreferences } from "./preferences";
import { stale, workspaceKeys } from "./query";
import { bankAccountSummaries } from "./standard";
import { useActiveTenant } from "./ui-hooks";

export function useBankSummaries() {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const summaries = useQuery({
    queryKey: [...workspaceKeys.banking(tenant), "summaries", bookId],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => bankAccountSummaries(bookId, { signal }),
  });
  return afterBook(book, summaries);
}

/** "GST" for an India workspace, "Tax" elsewhere or until the country is
 * known. */
export function useTaxName(): "GST" | "Tax" {
  const tenant = useActiveTenant();
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  return preferences.data?.country === "IN" ? "GST" : "Tax";
}
