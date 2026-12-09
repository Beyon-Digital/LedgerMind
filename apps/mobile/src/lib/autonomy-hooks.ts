//! The read and the command behind the Autonomy section of AI settings
//! (AI-first surface, requirements 5.1 to 5.6, 9.5): what the workspace policy
//! lets Copilot do on its own, and `workflow.policy.apply_preset`, the
//! person-only command that changes it. Each confirmed attempt carries a fresh
//! key, and the revision the person was looking at travels with it, so a stale
//! one changes nothing.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  financeV2Api,
  type ApplyPresetInput,
  type ApplyPresetResult,
  type Autonomy,
} from "@finops/api-client";

import { stale, workspaceKeys } from "./query";
import { runAttempt } from "./surface-commands";
import { useActiveTenant } from "./ui-hooks";

export function useAutonomy() {
  const tenant = useActiveTenant();
  return useQuery<Autonomy>({
    queryKey: workspaceKeys.autonomy(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => financeV2Api.reads.autonomy({ signal }),
  });
}

/** Apply a preset as the person. Whatever the answer, the setting is read
 * again: a success shows the new one, a stale refusal what someone else set. */
export function useApplyPreset() {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  return useMutation({
    mutationFn: (input: ApplyPresetInput) => {
      const payload: Record<string, string | number> = {
        preset: input.preset,
        expected_policy_revision: input.expected_policy_revision,
      };
      if (input.cap !== undefined) payload["cap"] = input.cap;
      if (input.currency !== undefined) payload["currency"] = input.currency;
      return runAttempt<ApplyPresetResult>(
        "workflow.policy.apply_preset",
        payload,
      );
    },
    onSettled: () => {
      void client.invalidateQueries({
        queryKey: workspaceKeys.autonomy(tenant),
      });
    },
  });
}
