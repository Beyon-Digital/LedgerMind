//! The quiet icon row under an answer: rate, share, retry. A rating is a filled
//! glyph and a selected state, never colour alone.

import React, { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Share, View } from "react-native";
import { sizing } from "@finops/design-tokens";
import { IconButton, NText, useTheme } from "@finops/ui-native";
import type { ConversationDetail, FeedbackRating } from "@finops/api-client";

import { copilotApi } from "../../lib/copilot-api";
import { workspaceKeys } from "../../lib/query";
import { activeTenantId } from "../../lib/workspace";

/** Save (`up`/`down`) or clear (`null`) the caller's rating of one answer. The
 * conversation cache changes at once and is put back when the server refuses. */
export function useMessageFeedback(conversationId: string | null) {
  const queryClient = useQueryClient();
  return async (
    messageId: string,
    rating: FeedbackRating | null,
  ): Promise<void> => {
    if (!conversationId) return;
    const key = workspaceKeys.copilotConversation(
      conversationId,
      activeTenantId() ?? "default",
    );
    const before =
      queryClient.getQueryData<ConversationDetail>(key)?.feedback?.[messageId];
    const write = (
      next: { rating: FeedbackRating; comment: string | null } | null,
    ) =>
      queryClient.setQueryData<ConversationDetail>(key, (previous) => {
        if (!previous) return previous;
        const feedback = { ...previous.feedback };
        if (next) feedback[messageId] = next;
        else delete feedback[messageId];
        return { ...previous, feedback };
      });
    write(rating ? { rating, comment: null } : null);
    try {
      if (rating) await copilotApi.setMessageFeedback(messageId, rating);
      else await copilotApi.clearMessageFeedback(messageId);
    } catch (error) {
      write(before ?? null);
      throw error;
    }
    // Again, in case a refetch that left before the save landed after it.
    write(rating ? { rating, comment: null } : null);
  };
}

const ROW = {
  flexDirection: "row",
  flexWrap: "wrap",
  alignItems: "center",
} as const;

function RetryButton({
  onPress,
  disabled,
  recovery = false,
}: {
  onPress: () => void;
  disabled: boolean;
  /** Under a failed or stopped run, where nothing bounces. */
  recovery?: boolean;
}): React.JSX.Element {
  return (
    <IconButton
      icon="refresh"
      variant="ghost"
      size={sizing.controlLg}
      release={recovery ? "snappy" : "lively"}
      accessibilityLabel="Retry"
      disabled={disabled}
      onPress={onPress}
    />
  );
}

/** The row under a failed or stopped run: retrying is the way forward. */
export function RecoveryActions({
  onRetry,
  disabled,
}: {
  onRetry: () => void;
  disabled: boolean;
}): React.JSX.Element {
  return (
    <View style={ROW}>
      <RetryButton onPress={onRetry} disabled={disabled} recovery />
    </View>
  );
}

export function ReplyActions({
  text,
  title,
  rating,
  onRate,
  onRetry,
  retryDisabled = false,
}: {
  /** The answer, as the markdown it was written in. */
  text: string;
  /** Names the share sheet. */
  title: string;
  rating: FeedbackRating | null;
  /** Rejects when the rating could not be saved. */
  onRate: (rating: FeedbackRating | null) => Promise<void>;
  /** Present only where this answer may be retried. */
  onRetry?: () => void;
  retryDisabled?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [problem, setProblem] = useState("");
  const saving = useRef(false);

  const rate = async (next: FeedbackRating | null) => {
    if (saving.current) return;
    saving.current = true;
    setProblem("");
    try {
      await onRate(next);
    } catch {
      setProblem(
        next ? "Couldn't save your rating." : "Couldn't clear your rating.",
      );
    } finally {
      saving.current = false;
    }
  };

  const share = async () => {
    setProblem("");
    try {
      // Closing the sheet resolves; only a sheet that cannot open rejects.
      await Share.share({ message: text, title }, { dialogTitle: title });
    } catch {
      setProblem("Couldn't share this reply.");
    }
  };

  const thumb = (value: FeedbackRating, label: string) => {
    const on = rating === value;
    return (
      <IconButton
        icon={value === "up" ? "thumb-up" : "thumb-down"}
        variant="ghost"
        size={sizing.controlLg}
        filled={on}
        color={on ? colors.textPrimary : undefined}
        accessibilityLabel={label}
        accessibilityState={{ selected: on }}
        onPress={() => void rate(on ? null : value)}
      />
    );
  };

  return (
    <View style={ROW}>
      {thumb("up", "Good reply")}
      {thumb("down", "Bad reply")}
      <IconButton
        icon="share"
        variant="ghost"
        size={sizing.controlLg}
        accessibilityLabel="Share reply"
        onPress={() => void share()}
      />
      {onRetry ? (
        <RetryButton onPress={onRetry} disabled={retryDisabled} />
      ) : null}
      {problem ? (
        <NText
          variant="caption"
          color={colors.dangerDefault}
          accessibilityRole="alert"
          accessibilityLiveRegion="polite"
        >
          {problem}
        </NText>
      ) : null}
    </View>
  );
}
