//! The choices of the account and contact pickers.

import { useQuery } from "@tanstack/react-query";

import { listCommercialContacts } from "../screens/money/api";
import type { SearchOption } from "../components/search-picker";
import { listBookAccounts, usePrimaryBook, type BookAccount } from "./finance";
import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

/** Active accounts, the likely kind first, without the money's own account. */
export function accountOptions(
  accounts: BookAccount[],
  preferred: string[],
  exclude?: string | null,
): SearchOption[] {
  const rank = (a: BookAccount) =>
    preferred.includes(a.account_type.toUpperCase()) ? 0 : 1;
  return accounts
    .filter((a) => a.is_active && a.id !== exclude)
    .sort((a, b) => rank(a) - rank(b))
    .map((a) => ({
      value: a.id,
      label: a.account_name,
      subtitle: a.account_number,
    }));
}

export function useChart() {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  return useQuery({
    queryKey: workspaceKeys.accounts(tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listBookAccounts(bookId as string, { signal }),
  });
}

/** Contacts as picker options, valued by the party id the commands take. */
export function usePartyOptions(kind: "CUSTOMER" | "VENDOR"): SearchOption[] {
  const tenant = useActiveTenant();
  const contacts = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "parties", kind],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts(kind, { signal }),
  });
  return (contacts.data ?? [])
    .filter((c) => c.party_id)
    .map((c) => ({ value: c.party_id as string, label: c.name }));
}
