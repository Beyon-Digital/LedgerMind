//! Reads behind the decision rows: pending approvals, pending AI suggestions,
//! the workspace base currency, and (best effort) the member names that turn
//! "requested by" into words.

import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";

import { accountingApi } from "../../lib/accounting-api";
import { copilotApi } from "../../lib/copilot-api";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { listApprovals } from "../payments/paymentsLib";
import { listMembers, suiteKeys } from "../suite/api";
import {
  approvalDecision,
  suggestionDecision,
  triggerRunDecision,
  useHiddenDecisions,
  type Decision,
} from "./decisions";

/** Both lists load with the same page size so Home and Tasks share one cache
 * entry per list. */
const PAGE = 50;

export interface DecisionsState {
  decisions: Decision[];
  /** Nothing has arrived yet. */
  loading: boolean;
  /** Every list failed. */
  failed: boolean;
  /** Some lists failed while others loaded. */
  partial: boolean;
  error: unknown;
  retry: () => void;
  /** The workspace base currency code, once preferences have loaded. */
  currency: string | null;
}

export function useBaseCurrency(): string | null {
  const tenant = useActiveTenant();
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  return preferences.data?.base_currency || null;
}

export function useDecisions(): DecisionsState {
  const tenant = useActiveTenant();
  const currency = useBaseCurrency();
  const isHidden = useHiddenDecisions();
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(PAGE, { signal }),
  });
  const approvals = useQuery({
    queryKey: workspaceKeys.approvals("REQUESTED", tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listApprovals("REQUESTED", { signal }),
  });
  const triggerRuns = useQuery({
    queryKey: workspaceKeys.copilotTriggerRuns(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => copilotApi.triggerRunsNeedingAttention({ signal }),
  });
  // Names are a nicety: people without the access to list members still see
  // every decision, just "requested by a teammate".
  const members = useQuery({
    queryKey: suiteKeys.members(),
    staleTime: stale.tenants,
    retry: false,
    queryFn: ({ signal }) => listMembers({ signal }),
  });

  const approvalItems = approvals.data?.items;
  const suggestionItems = suggestions.data;
  const triggerItems = triggerRuns.data;
  const memberItems = members.data;
  const decisions = useMemo(() => {
    const now = Date.now();
    return [
      ...(approvalItems ?? []).map((a) => approvalDecision(a, memberItems ?? [], now)),
      ...(triggerItems ?? []).flatMap((run) => triggerRunDecision(run, now) ?? []),
      ...(suggestionItems ?? []).map((s, i) => suggestionDecision(s, currency, i, now)),
    ].filter((d) => !isHidden(d.key));
  }, [approvalItems, triggerItems, suggestionItems, memberItems, currency, isHidden]);

  const failed = suggestions.isError && approvals.isError && triggerRuns.isError;
  const partial = !failed && (suggestions.isError || approvals.isError || triggerRuns.isError);
  return {
    decisions,
    loading:
      (suggestions.isLoading || approvals.isLoading || triggerRuns.isLoading) &&
      decisions.length === 0,
    failed,
    partial,
    error: suggestions.error ?? approvals.error ?? triggerRuns.error,
    retry: () => {
      if (suggestions.isError) void suggestions.refetch();
      if (approvals.isError) void approvals.refetch();
      if (triggerRuns.isError) void triggerRuns.refetch();
    },
    currency,
  };
}
