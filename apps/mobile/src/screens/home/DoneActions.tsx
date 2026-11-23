//! What a person can do about one thing Copilot did on its own (requirements
//! 1.3 to 1.8): undo it, send it back to Copilot to correct, say it looks right,
//! or open the record it wrote or the record that reversed it. Shared by Done for
//! you and the AI activity log, so a row can only offer what the same row offers
//! in the other.

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import {
  compensationRecord,
  lacksPermission,
  recordLabel,
  type DoneForYouItem,
} from "@finops/api-client";
import { Button, Notice } from "@finops/ui-native";

import { askRoute } from "../../lib/ask-context";
import { useAcknowledge } from "../../lib/done-for-you-hooks";
import { refusalReason } from "../../lib/surface-commands";
import { recordRoute } from "../../lib/surface-routes";

export function DoneActions({
  item,
  title,
  onUndo,
  correct = true,
}: {
  item: DoneForYouItem;
  /** What the change is called; names each button for a screen reader. */
  title: string;
  onUndo: () => void;
  /** Whether "Correct" is on offer (the activity log offers it only for a write
   * that ran on its own). */
  correct?: boolean;
}): React.JSX.Element {
  const router = useRouter();
  const acknowledge = useAcknowledge();
  const route = recordRoute(item.record, item.state);
  const reversal = compensationRecord(item);
  const reversalRoute = reversal
    ? recordRoute(reversal.record, item.state)
    : null;
  const compensated = item.undone !== null || item.compensated !== null;

  return (
    <View style={{ gap: 8 }}>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
        {item.undo.available ? (
          <Button
            variant="secondary"
            hitSlop={4}
            accessibilityLabel={`Undo: ${title}`}
            onPress={onUndo}
          >
            Undo
          </Button>
        ) : null}
        {correct ? (
          <Button
            variant="ghost"
            hitSlop={4}
            accessibilityLabel={`Correct: ${title}`}
            onPress={() =>
              router.push(
                askRoute({
                  kind: "ai_action",
                  id: item.approval_id,
                  label: recordLabel(title),
                }) as never,
              )
            }
          >
            Correct
          </Button>
        ) : null}
        {item.state === "done" && !compensated ? (
          <Button
            variant="ghost"
            hitSlop={4}
            accessibilityLabel={`Looks right: ${title}`}
            loading={acknowledge.isPending}
            onPress={() => acknowledge.mutate(item.approval_id)}
          >
            Looks right
          </Button>
        ) : null}
        {route ? (
          <Button
            variant="ghost"
            hitSlop={4}
            accessibilityLabel={`Open: ${title}`}
            onPress={() => router.push(route as never)}
          >
            Open
          </Button>
        ) : null}
        {reversal && reversalRoute ? (
          <Button
            variant="ghost"
            hitSlop={4}
            accessibilityLabel={`${reversal.label}: ${title}`}
            onPress={() => router.push(reversalRoute as never)}
          >
            {reversal.label}
          </Button>
        ) : null}
      </View>
      {acknowledge.isError ? (
        <Notice
          tone="danger"
          action={
            <Button
              variant="ghost"
              size="sm"
              hitSlop={8}
              disabled={acknowledge.isPending}
              onPress={() => acknowledge.mutate(item.approval_id)}
            >
              Try again
            </Button>
          }
        >
          {lacksPermission(refusalReason(acknowledge.error))
            ? "You don’t have permission to mark this as reviewed. Ask a workspace owner to change your access."
            : "That did not go through. Nothing was changed."}
        </Notice>
      ) : null}
    </View>
  );
}
