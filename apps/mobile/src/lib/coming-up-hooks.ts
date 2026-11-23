//! The read behind Coming up (AI-first surface, requirements 4.1 to 4.5): dated
//! things ahead for the next 14 days, and anything already overdue.

import { useQuery } from "@tanstack/react-query";
import { financeV2Api, type ComingUpPage } from "@finops/api-client";

import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

/** The window Home shows. */
export const COMING_UP_DAYS = 14;

export function useComingUp() {
  const tenant = useActiveTenant();
  return useQuery<ComingUpPage>({
    queryKey: workspaceKeys.comingUp(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) =>
      financeV2Api.reads.comingUp({ days: COMING_UP_DAYS }, { signal }),
  });
}
