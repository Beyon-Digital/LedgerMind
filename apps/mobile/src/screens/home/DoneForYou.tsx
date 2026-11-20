//! Done for you (requirements 1.1 to 1.8, 9.2): what the workspace policy let
//! Copilot do on its own in the last 30 days, newest first, with what it
//! changed, the rule that allowed it and where it stands, in words. A person can
//! undo it, send it back to Copilot to correct, or say it looks right. Mirrors
//! the web section.

import React, { useRef, useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import {
  formatAmount,
  itemTitle,
  orderForReview,
  readableView,
  relativeWords,
  standing,
  type DoneForYouItem,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  Notice,
  NText,
  ReadableChange,
  RowSkeleton,
  useTheme,
} from "@finops/ui-native";

import { Disclosure } from "../../components/disclosure";
import { useDoneForYou } from "../../lib/done-for-you-hooks";
import { queryError } from "../../lib/ui-hooks";
import { DoneActions } from "./DoneActions";
import { UndoSheet } from "./UndoSheet";

/** How many rows show before "Show more". */
const SHOWN = 5;

export function DoneRow({
  item,
  onUndo,
}: {
  item: DoneForYouItem;
  onUndo: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const title = itemTitle(item);
  const readable = readableView(item.readable);
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  const ran = relativeWords(item.ran_at ?? item.requested_at);
  const line = standing(item);
  const settled = item.state === "done" || item.state === "reviewed";
  const note =
    !item.undo.available && item.undo.reason !== "compensated"
      ? item.undo.words
      : null;

  return (
    <Card>
      <View style={{ gap: 10 }}>
        <View
          style={{ flexDirection: "row", gap: 12, alignItems: "flex-start" }}
        >
          <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
            <NText variant="strong" color={colors.textPrimary}>
              {title}
            </NText>
            <NText variant="small" color={colors.textTertiary}>
              {[`By ${item.channel_words}`, ran ? `Ran ${ran}` : null]
                .filter(Boolean)
                .join(" · ")}
            </NText>
          </View>
          <View style={{ alignItems: "flex-end", gap: 4 }}>
            {amount ? (
              <NText variant="strong" color={colors.textPrimary}>
                {amount}
              </NText>
            ) : null}
            <Badge tone={settled ? "success" : "neutral"}>
              {item.state_words}
            </Badge>
          </View>
        </View>

        {item.rule ? (
          <NText variant="label" color={colors.textSecondary}>
            {item.rule.text}
          </NText>
        ) : null}
        {line ? (
          <NText variant="label" color={colors.textPrimary}>
            {line}
          </NText>
        ) : null}
        {readable ? (
          <Disclosure label="What changed">
            <ReadableChange change={readable} showHeadline={false} />
          </Disclosure>
        ) : null}
        {note ? (
          <NText variant="label" color={colors.textSecondary}>
            {note}
          </NText>
        ) : null}

        <DoneActions item={item} title={title} onUndo={onUndo} />
      </View>
    </Card>
  );
}

export function DoneForYou(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const state = useDoneForYou();
  const [shown, setShown] = useState(SHOWN);
  // The row being undone is held by id, outside the visible rows: its answer
  // stays up while the list refreshes and reorders behind it.
  const [undoingId, setUndoingId] = useState<string | null>(null);
  const undoing =
    state.items.find((item) => item.approval_id === undoingId) ?? null;
  const unchecked = useRef(new Map<string, boolean>());
  for (const item of state.items) {
    if (!unchecked.current.has(item.approval_id)) {
      unchecked.current.set(item.approval_id, item.state === "done");
    }
  }
  const ordered = orderForReview(state.items, unchecked.current);
  const rows = ordered.slice(0, shown);
  const more = ordered.length > shown || state.hasMore;

  return (
    <View style={{ gap: 10 }}>
      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        <NText
          variant="heading"
          color={colors.textPrimary}
          style={{ flex: 1 }}
          accessibilityRole="header"
        >
          Done for you
        </NText>
        {state.unreviewed > 0 ? (
          <Badge tone="neutral">{`${state.unreviewed} to check`}</Badge>
        ) : null}
      </View>
      {state.failed ? (
        <View style={{ gap: 8 }}>
          <Notice tone="danger">
            {`Couldn’t load what Copilot did. ${queryError(state.error)}`}
          </Notice>
          <Button variant="secondary" onPress={state.retry}>
            Try again
          </Button>
        </View>
      ) : state.loading ? (
        <View accessibilityLabel="Loading what Copilot did" style={{ gap: 10 }}>
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : rows.length === 0 ? (
        <Card>
          <EmptyState
            icon="sparkles"
            title="Nothing done on its own yet"
            body="When Copilot does routine work on its own, it shows here for you to check."
            action={
              <Button
                variant="ghost"
                onPress={() => router.push("/money/documents/new" as never)}
              >
                Add a document
              </Button>
            }
          />
        </Card>
      ) : (
        <View style={{ gap: 10 }}>
          {state.partial ? (
            <View style={{ gap: 8 }}>
              <Notice tone="warning">
                Some items couldn’t load. The ones that did are shown.
              </Notice>
              <Button variant="secondary" onPress={state.retry}>
                Try again
              </Button>
            </View>
          ) : null}
          {rows.map((item) => (
            <DoneRow
              key={item.approval_id}
              item={item}
              onUndo={() => setUndoingId(item.approval_id)}
            />
          ))}
          {more && !state.partial ? (
            <Button
              variant="secondary"
              loading={state.loadingMore}
              onPress={() => {
                setShown((n) => n + SHOWN);
                if (ordered.length <= shown + SHOWN && state.hasMore) {
                  state.loadMore();
                }
              }}
            >
              Show more
            </Button>
          ) : null}
        </View>
      )}
      {undoing ? (
        <UndoSheet
          key={undoing.approval_id}
          item={undoing}
          open
          onOpenChange={(open) => {
            if (!open) setUndoingId(null);
          }}
        />
      ) : null}
    </View>
  );
}
