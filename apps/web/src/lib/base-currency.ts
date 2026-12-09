//! The currency the open workspace's books are kept in, for amounts that carry no
//! currency of their own (balances, journal lines, reports, stock values).

import { useQuery } from "@tanstack/react-query";

import { getEntityProfile } from "./preferences";
import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

/** `null` until it is known: the amount is then grouped with no symbol, never
 * labelled with a guess. */
export function useBaseCurrency(): string | null {
  const tenant = useActiveTenant();
  const profile = useQuery({
    queryKey: workspaceKeys.entityProfile(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });
  return profile.data?.functional_currency || null;
}
