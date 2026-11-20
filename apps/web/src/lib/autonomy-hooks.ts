//! The read and the command behind the Autonomy section of AI settings
//! (AI-first surface, requirements 5.1 to 5.6): what the workspace policy lets
//! Copilot do on its own, and `workflow.policy.apply_preset`, the person-only
//! command that changes it. Each confirmed attempt carries a fresh idempotency
//! key; a retry after a refusal is a new attempt. The revision the person was
//! looking at travels with the command, and a stale one changes nothing.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  financeV2Api,
  type ApplyPresetInput,
  type ApplyPresetResult,
  type Autonomy,
} from "@finops/api-client";

import { resultOf } from "./done-for-you-hooks";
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

/** Apply a preset as the person. Whatever the answer, the autonomy read is
 * fetched again: a success shows the new setting, a refusal for a stale revision
 * shows what someone else changed it to. */
export function useApplyPreset() {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  return useMutation({
    mutationFn: async (input: ApplyPresetInput) => {
      const payload: Record<string, string | number> = {
        preset: input.preset,
        expected_policy_revision: input.expected_policy_revision,
      };
      if (input.cap !== undefined) payload["cap"] = input.cap;
      if (input.currency !== undefined) payload["currency"] = input.currency;
      const result = await financeV2Api.commandWithRecovery(
        "workflow.policy.apply_preset",
        payload,
        `workflow.policy.apply_preset-${crypto.randomUUID()}`,
      );
      return resultOf<ApplyPresetResult>(result);
    },
    onSettled: () => {
      void client.invalidateQueries({ queryKey: workspaceKeys.autonomy(tenant) });
    },
  });
}
