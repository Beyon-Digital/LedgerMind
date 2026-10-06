//! screen.bank-matched (native) — the committed match's evidence card:
//! rule, policy, allocations. `produced`/`linked_payment_id` distinguish a
//! newly recorded payment from a link to an existing record.

import React from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  Kv,
  ListRow,
  MoneyText,
  NText,
  RowSkeleton,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  fetchMatch,
  matchAllocations,
  rightAllocations,
} from "../../lib/payments";
import { ScreenShell } from "../../components/shell";

export function BankMatchedScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const { match: matchId } = useLocalSearchParams<{ match?: string }>();
  const tenant = useActiveTenant();

  const matchQ = useQuery({
    queryKey: workspaceKeys.reconMatch(matchId ?? "none", tenant),
    queryFn: ({ signal }) => fetchMatch(matchId!, { signal }),
    enabled: !!matchId,
    staleTime: stale.feed,
  });
  const m = matchQ.data;

  return (
    <ScreenShell title="Transfer matched" scroll>
      {!matchId ? (
        <CardShell>
          <EmptyState
            title="No match selected"
            body="Committed matches open here from Bank activity."
          />
        </CardShell>
      ) : matchQ.isLoading || !m ? (
        <RowSkeleton />
      ) : matchQ.error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {matchQ.error.message}
        </NText>
      ) : (
        <View style={{ gap: 14 }}>
          <CardShell>
            <View
              style={{
                flexDirection: "row",
                justifyContent: "space-between",
                alignItems: "center",
              }}
            >
              <NText variant="headingSm" color={colors.textPrimary}>
                {m.rule.toLowerCase().replace(/_/g, " ")}
              </NText>
              <Badge tone={m.state === "COMMITTED" ? "success" : "neutral"}>
                {m.state}
              </Badge>
            </View>
            <View style={{ marginTop: 10 }}>
              <Kv
                label="Difference"
                value={<MoneyText amount={m.difference} variant="strong" />}
              />
              <Kv label="Policy" value={`${m.policy_id}/${m.policy_version}`} />
              {m.linked_payment_id ? (
                <Kv label="Linked payment" value={m.linked_payment_id} />
              ) : null}
            </View>
            <NText
              variant="small"
              color={colors.textSecondary}
              style={{ marginTop: 10 }}
            >
              {m.linked_payment_id
                ? "Matched to an already-recorded payment — no new receipt was created."
                : "Committed — the line no longer counts as unexplained."}
            </NText>
          </CardShell>
          <CardShell title="Allocations">
            {matchAllocations(m).map((a) => (
              <ListRow
                key={`${a.side}:${a.kind}:${a.id}`}
                icon={a.side === "left" ? "bank" : "document"}
                title={`${a.kind} ${a.id.slice(0, 8)}…`}
                subtitle={a.side === "left" ? "bank line" : "ledger"}
                trailingTop={<MoneyText amount={a.amount} variant="small" />}
              />
            ))}
            {matchAllocations(m).length === 0 ? (
              <NText variant="small" color={colors.textTertiary}>
                No allocations recorded on the match.
              </NText>
            ) : null}
          </CardShell>
          {rightAllocations(m).length ? null : null}
          <Button
            variant="secondary"
            block
            onPress={() =>
              router.replace(
                `/banking/session?session=${m.session_id}` as never,
              )
            }
          >
            Back to session
          </Button>
        </View>
      )}
    </ScreenShell>
  );
}

export default BankMatchedScreen;
