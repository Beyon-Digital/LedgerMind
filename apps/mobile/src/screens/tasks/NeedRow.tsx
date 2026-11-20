//! One thing that waits for a person: who asked, what, when, how much, why it
//! waits, what it would change, and the actions that are safe from a list. The
//! server says how each row can be decided: approve or reject here, reject only
//! (a held AI approval nothing would run), the record's own screen, or nobody
//! from here. An accepted suggestion first shows what will happen. Mirrors the
//! web `NeedRow`; money is shown as the string the server sent.

import React, { useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  decisionErrorText,
  describePayload,
  formatAmount,
  isRecordKind,
  needWhen,
  PERMISSION_TEXT,
  readableView,
  recordLabel,
  type NeedItem,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Card,
  Notice,
  NText,
  ReadableChange,
  useTheme,
} from "@finops/ui-native";

import { Disclosure } from "../../components/disclosure";
import { Sheet } from "../../components/sheet";
import { accountingApi } from "../../lib/api";
import { askRoute } from "../../lib/ask-context";
import { decideNeed, type Verdict } from "../../lib/needs-you-decide";
import { dropNeed } from "../../lib/needs-you-hooks";
import { stale, workspaceKeys } from "../../lib/query";
import { openRoute } from "../../lib/surface-routes";
import { useActiveTenant } from "../../lib/ui-hooks";

/** Whether accepting here posts something that needs a second look first. */
function isSuggestionAccept(item: NeedItem): boolean {
  return (
    item.decide.kind === "inline" &&
    item.decide.approve.via === "copilot.suggestion.accept"
  );
}

export function NeedRow({
  item,
  compact = false,
  unseen = false,
}: {
  item: NeedItem;
  /** Home lists several rows, so what a change does sits behind a disclosure;
   * Tasks shows it open, where the decision is made. */
  compact?: boolean;
  /** The row arrived after the person last looked. Said in words. */
  unseen?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [lastVerdict, setLastVerdict] = useState<Verdict | null>(null);

  const decide = item.decide;
  const accepting = isSuggestionAccept(item);
  const readable = readableView(item.readable);
  const route = openRoute(item.open);

  const resolve = useMutation({
    mutationFn: (verdict: Verdict) => decideNeed(item, verdict),
    onMutate: (verdict) => {
      setError(null);
      setLastVerdict(verdict);
    },
    onSuccess: (_, verdict) => {
      setConfirming(false);
      dropNeed(client, tenant, item.key);
      if (item.kind === "suggestion") {
        void client.invalidateQueries({
          queryKey: workspaceKeys.suggestions(tenant),
        });
      }
      // A bill decision moves the bill, and an accepted suggestion posts a
      // journal: balances and book-scoped reads move.
      if (
        verdict === "APPROVE" &&
        (accepting ||
          (decide.kind === "inline" &&
            decide.approve.via === "payables.bill.decide"))
      ) {
        void client.invalidateQueries({
          queryKey: workspaceKeys.overview(tenant),
        });
        void client.invalidateQueries({
          queryKey: workspaceKeys.books(tenant),
        });
      }
    },
    onError: (e) => setError(decisionErrorText(e)),
  });
  const busy = resolve.isPending;

  const askRecord = decide.kind === "reject_only" ? decide.ask_copilot : null;
  const askKind =
    askRecord && isRecordKind(askRecord.kind) ? askRecord.kind : null;
  const askCopilot =
    askRecord && askKind
      ? () =>
          router.push(
            askRoute({
              kind: askKind,
              id: askRecord.id,
              label: recordLabel(
                readable?.headline ?? item.detail ?? item.title,
              ),
            }) as never,
          )
      : null;

  // What accepting posts, from the suggestion itself, once the sheet opens.
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(tenant),
    staleTime: stale.feed,
    retry: false,
    enabled: confirming,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
  });
  const suggestion = suggestions.data?.find((s) => s.id === item.id);
  const fields = suggestion
    ? describePayload(
        suggestion.proposed_amount && !("amount" in (suggestion.payload ?? {}))
          ? { ...suggestion.payload, amount: suggestion.proposed_amount }
          : suggestion.payload,
        item.currency,
      )
    : [];
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  const when = needWhen(item);
  const accessibleName = item.title;

  return (
    <Card>
      <View style={{ gap: 10 }}>
        <View
          style={{ flexDirection: "row", gap: 12, alignItems: "flex-start" }}
        >
          <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
            <NText
              variant="strong"
              color={colors.textPrimary}
              accessibilityRole="header"
            >
              {item.title}
            </NText>
            {item.detail ? (
              <NText variant="label" color={colors.textSecondary}>
                {item.detail}
              </NText>
            ) : null}
            <NText variant="small" color={colors.textTertiary}>
              {[item.who, when].filter(Boolean).join(" · ")}
            </NText>
          </View>
          <View style={{ alignItems: "flex-end", gap: 4 }}>
            {amount ? (
              <NText variant="strong" color={colors.textPrimary}>
                {amount}
              </NText>
            ) : null}
            {unseen ? <Badge tone="neutral">New</Badge> : null}
          </View>
        </View>

        <NText variant="label" color={colors.textSecondary}>
          {item.waiting_reason.words}
        </NText>

        {readable && compact ? (
          <Disclosure label="What it changes">
            <ReadableChange
              change={readable}
              rule={item.rule}
              showHeadline={false}
            />
          </Disclosure>
        ) : readable ? (
          <ReadableChange
            change={readable}
            rule={item.rule}
            showHeadline={false}
          />
        ) : null}

        {decide.kind === "reject_only" || decide.kind === "none" ? (
          <NText variant="label" color={colors.textPrimary}>
            {decide.why}
          </NText>
        ) : null}

        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
          {decide.kind === "inline" ? (
            <>
              <Button
                variant="secondary"
                hitSlop={4}
                accessibilityLabel={`${accepting ? "Accept" : "Approve"}: ${accessibleName}`}
                disabled={busy}
                onPress={() => {
                  if (accepting) {
                    setError(null);
                    setConfirming(true);
                  } else {
                    resolve.mutate("APPROVE");
                  }
                }}
              >
                {accepting
                  ? "Accept"
                  : busy && lastVerdict === "APPROVE"
                    ? "Approving"
                    : "Approve"}
              </Button>
              <Button
                variant="secondary"
                hitSlop={4}
                accessibilityLabel={`Reject: ${accessibleName}`}
                disabled={busy}
                onPress={() => resolve.mutate("REJECT")}
              >
                {busy && lastVerdict === "REJECT" ? "Rejecting" : "Reject"}
              </Button>
            </>
          ) : null}
          {decide.kind === "reject_only" ? (
            <>
              <Button
                variant="secondary"
                hitSlop={4}
                accessibilityLabel={`Reject: ${accessibleName}`}
                disabled={busy}
                onPress={() => resolve.mutate("REJECT")}
              >
                {busy ? "Rejecting" : "Reject"}
              </Button>
              {askCopilot ? (
                <Button
                  variant="ghost"
                  hitSlop={4}
                  accessibilityLabel={`Ask Copilot to do it: ${accessibleName}`}
                  disabled={busy}
                  onPress={askCopilot}
                >
                  Ask Copilot to do it
                </Button>
              ) : null}
            </>
          ) : null}
          {route ? (
            <Button
              variant="ghost"
              hitSlop={4}
              accessibilityLabel={`${decide.kind === "open_record" ? "Review" : "Open"}: ${accessibleName}`}
              onPress={() => router.push(route as never)}
            >
              {decide.kind === "open_record" ? "Review" : "Open"}
            </Button>
          ) : null}
        </View>

        {error && !confirming ? (
          <Notice
            tone="danger"
            action={
              lastVerdict && resolve.isError && error !== PERMISSION_TEXT ? (
                <Button
                  variant="ghost"
                  size="sm"
                  hitSlop={8}
                  disabled={busy}
                  onPress={() => resolve.mutate(lastVerdict)}
                >
                  Try again
                </Button>
              ) : undefined
            }
          >
            {error}
          </Notice>
        ) : null}
      </View>

      {accepting ? (
        <Sheet
          open={confirming}
          title="Accept this suggestion?"
          subtitle="This posts a journal entry to your books. Check the details first."
          onClose={() => {
            if (!resolve.isPending) {
              setConfirming(false);
              setError(null);
            }
          }}
          footer={
            <>
              <Button
                variant="ghost"
                disabled={resolve.isPending}
                onPress={() => {
                  setConfirming(false);
                  setError(null);
                }}
              >
                Not now
              </Button>
              <Button
                loading={resolve.isPending}
                onPress={() => resolve.mutate("APPROVE")}
              >
                Accept
              </Button>
            </>
          }
        >
          <View style={{ gap: 10 }}>
            <NText variant="strong" color={colors.textPrimary}>
              {item.title}
            </NText>
            {item.detail ? (
              <NText variant="label" color={colors.textSecondary}>
                {item.detail}
              </NText>
            ) : null}
            {amount ? (
              <View>
                <NText variant="small" color={colors.textTertiary}>
                  Amount
                </NText>
                <NText variant="body" color={colors.textPrimary}>
                  {amount}
                </NText>
              </View>
            ) : null}
            {fields
              .filter(
                (field) =>
                  field.value !== item.detail &&
                  !(amount && field.label.toLowerCase() === "amount"),
              )
              .map((field) => (
                <View key={field.label}>
                  <NText variant="small" color={colors.textTertiary}>
                    {field.label}
                  </NText>
                  {Array.isArray(field.value) ? (
                    field.value.map((line, i) => (
                      <NText key={i} variant="body" color={colors.textPrimary}>
                        {line}
                      </NText>
                    ))
                  ) : (
                    <NText variant="body" color={colors.textPrimary}>
                      {field.value}
                    </NText>
                  )}
                </View>
              ))}
            {error ? (
              <Notice
                tone="danger"
                action={
                  error !== PERMISSION_TEXT ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      hitSlop={8}
                      disabled={resolve.isPending}
                      onPress={() => resolve.mutate("APPROVE")}
                    >
                      Try again
                    </Button>
                  ) : undefined
                }
              >
                {error}
              </Notice>
            ) : null}
          </View>
        </Sheet>
      ) : null}
    </Card>
  );
}
