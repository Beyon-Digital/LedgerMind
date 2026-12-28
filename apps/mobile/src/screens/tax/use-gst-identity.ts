//! The business's name and GSTIN as the books already hold them, so the papers
//! never ask for what is known. Empty while loading, or when there is none.

import { useQuery } from "@tanstack/react-query";
import { taxV2Api } from "@finops/api-client";

import { getEntityProfile } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";

const GSTIN = /^\d{2}[A-Z0-9]{13}$/;

export function useGstIdentity(): { name: string; gstin: string } {
  const tenant = useActiveTenant();
  const profile = useQuery({
    queryKey: workspaceKeys.entityProfile(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });
  const registrations = useQuery({
    queryKey: workspaceKeys.taxRegistrations(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) =>
      taxV2Api.registrations({ include_inactive: true }, { signal }),
  });
  const numbered = (registrations.data?.registrations ?? []).filter(
    (r) => r.is_active && GSTIN.test(r.registration_number),
  );
  return {
    name: profile.data?.legal_name || profile.data?.display_name || "",
    gstin:
      (numbered.find((r) => r.is_default) ?? numbered[0])
        ?.registration_number ?? "",
  };
}
