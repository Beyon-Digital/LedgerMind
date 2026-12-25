//! Whether India's controls show, and which GST registration they are about.
//! Everything here is off until the answer is in, so nothing flashes for a
//! workspace that has no India registration.

import { useQuery, type QueryClient } from "@tanstack/react-query";
import {
  INDIA_WITHHOLDING_PACK,
  activeGstRegistration,
  checksInputCredit,
  indiaControlsVisible,
  taxV2Api,
  type TaxRegistration,
} from "@finops/api-client";

import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";

export interface India {
  /** An India registration is active. */
  visible: boolean;
  /** The active GST registration, when there is one. */
  gst: TaxRegistration | null;
  /** Its rules decide whether input tax can be claimed. */
  checksCredit: boolean;
  /** Sections for tax withheld or collected are set up. */
  withholding: boolean;
  /** The answer is in, or cannot be had. Until then nothing is shown. */
  settled: boolean;
}

const preferencesQuery = (tenant: string) => ({
  queryKey: workspaceKeys.preferences(tenant),
  queryFn: ({ signal }: { signal: AbortSignal }) => getPreferences({ signal }),
  staleTime: stale.accounts,
});
const registrationsQuery = (tenant: string) => ({
  queryKey: workspaceKeys.taxRegistrations(tenant),
  queryFn: ({ signal }: { signal: AbortSignal }) =>
    taxV2Api.registrations({ include_inactive: true }, { signal }),
  staleTime: stale.tax,
});
const inIndia = (country: string | undefined) => country?.toUpperCase() === "IN";

function read(query: Parameters<typeof indiaControlsVisible>[0]): Omit<India, "settled"> {
  const visible = indiaControlsVisible(query);
  const registrations = visible ? (query.data?.registrations ?? []) : [];
  const gst = activeGstRegistration(registrations);
  return {
    visible,
    gst,
    checksCredit: gst !== null && checksInputCredit(gst),
    withholding: registrations.some((r) => r.is_active && r.pack_id === INDIA_WITHHOLDING_PACK),
  };
}

export function useIndia(): India {
  const tenant = useActiveTenant();
  const preferences = useQuery(preferencesQuery(tenant));
  const indian = inIndia(preferences.data?.country);
  const registrations = useQuery({
    ...registrationsQuery(tenant),
    enabled: indian,
  });
  return {
    ...read(registrations),
    settled: !preferences.isPending && !(indian && registrations.isPending),
  };
}

/** The same answer for a step that must not go ahead without it. Rejects when
 * it cannot be had. */
export async function readIndia(
  client: QueryClient,
  tenant: string,
): Promise<Omit<India, "settled">> {
  const preferences = await client.fetchQuery(preferencesQuery(tenant));
  if (!inIndia(preferences.country)) return read({ isSuccess: false });
  return read({ isSuccess: true, data: await client.fetchQuery(registrationsQuery(tenant)) });
}
