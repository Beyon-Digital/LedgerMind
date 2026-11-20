//! The read behind the Autonomy section of AI settings (AI-first surface,
//! requirements 5.1 to 5.6, 9.5): what the workspace policy lets Copilot do on
//! its own. The native app only reads it; changing the preset is on the web.

import { useQuery } from "@tanstack/react-query";
import { financeV2Api, type Autonomy } from "@finops/api-client";

import { stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

export function useAutonomy() {
  const tenant = useActiveTenant();
  return useQuery<Autonomy>({
    queryKey: workspaceKeys.autonomy(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => financeV2Api.reads.autonomy({ signal }),
  });
}
