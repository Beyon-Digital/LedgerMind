import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { taxV2Api } from "@finops/api-client";

import { useIsFirmMember } from "../features/firm/api";
import { getPreferences } from "../lib/preferences";
import { stale, workspaceKeys } from "../lib/query";
import { useActiveTenant } from "../lib/ui-hooks";
import { sectionsFor, type Section } from "./nav";

/** The menu for the open workspace. The country is read the way the tax screen
 * reads it, under the same keys, so neither is asked twice. Someone in a firm
 * gets Clients above Home. */
export function useSections(): Section[] {
  const tenant = useActiveTenant();
  const profile = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "profile"],
    queryFn: ({ signal }) => taxV2Api.profile({ signal }),
    staleTime: stale.tax,
  });
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    queryFn: ({ signal }) => getPreferences({ signal }),
    staleTime: stale.tenants,
  });
  const country = profile.data?.country ?? preferences.data?.country;
  const firmMember = useIsFirmMember();
  return useMemo(() => sectionsFor(country, firmMember), [country, firmMember]);
}
