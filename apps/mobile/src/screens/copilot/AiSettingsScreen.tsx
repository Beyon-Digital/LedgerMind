//! AI settings on the phone (requirement 9.5): what the workspace lets Copilot
//! do on its own, read only. Which preset is active, its summary in words, what
//! always needs a person and what Copilot can never do, and who may change it.
//! Changing the preset is on the web in this phase. Money in the rules arrives
//! as words from the server, with any cap through `format_money`.

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import {
  actCopy,
  changedLine,
  formatAmount,
  hasNoActivePolicy,
  type Autonomy,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Divider,
  Notice,
  NText,
  RowSkeleton,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { useAutonomy } from "../../lib/autonomy-hooks";
import { queryError } from "../../lib/ui-hooks";

function Words({
  title,
  items,
}: {
  title: string;
  items: readonly string[];
}): React.JSX.Element | null {
  const { colors } = useTheme();
  if (items.length === 0) return null;
  return (
    <View style={{ gap: 6 }}>
      <NText
        variant="strong"
        color={colors.textPrimary}
        accessibilityRole="header"
      >
        {title}
      </NText>
      {items.map((item) => (
        <NText key={item} variant="label" color={colors.textSecondary}>
          {`• ${item}`}
        </NText>
      ))}
    </View>
  );
}

function AutonomyCard({ autonomy }: { autonomy: Autonomy }): React.JSX.Element {
  const { colors } = useTheme();
  const changed = changedLine(autonomy);
  const noPolicy = hasNoActivePolicy(autonomy);
  return (
    <View style={{ gap: 16 }}>
      <View style={{ gap: 10 }}>
        <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
          <NText
            variant="heading"
            color={colors.textPrimary}
            style={{ flex: 1 }}
            accessibilityRole="header"
          >
            Autonomy
          </NText>
          <Badge tone="neutral">{autonomy.label}</Badge>
        </View>
        <NText variant="body" color={colors.textPrimary}>
          {autonomy.summary}
        </NText>
        {autonomy.cap ? (
          <NText variant="label" color={colors.textSecondary}>
            {`Cap: ${formatAmount(autonomy.cap, autonomy.currency)}`}
          </NText>
        ) : null}
        {changed ? (
          <NText variant="small" color={colors.textTertiary}>
            {changed}
          </NText>
        ) : null}
      </View>

      {noPolicy ? (
        <View style={{ gap: 6 }}>
          <NText
            variant="strong"
            color={colors.textPrimary}
            accessibilityRole="header"
          >
            No policy is active
          </NText>
          <NText variant="label" color={colors.textSecondary}>
            {autonomy.can_change
              ? "Nothing Copilot proposes goes ahead until a preset is chosen. Choose one on the web."
              : "A preset has to be chosen to start one. Ask a workspace owner."}
          </NText>
        </View>
      ) : autonomy.preset === "custom" ? (
        <View style={{ gap: 8 }}>
          <NText
            variant="strong"
            color={colors.textPrimary}
            accessibilityRole="header"
          >
            Custom rules
          </NText>
          {autonomy.rules.map((rule) => (
            <NText
              key={rule.rule_key}
              variant="label"
              color={colors.textSecondary}
            >
              {`• ${rule.words}`}
            </NText>
          ))}
          <NText variant="label" color={colors.textSecondary}>
            {`${autonomy.default_words}.`}
          </NText>
          <NText variant="small" color={colors.textTertiary}>
            Custom rules can’t be edited here.
          </NText>
        </View>
      ) : null}

      <Divider />
      <Words title="Always needs a person" items={autonomy.always_person} />
      <Words title="Copilot can never" items={autonomy.never} />
      <Divider />

      <NText variant="label" color={colors.textSecondary}>
        {actCopy(autonomy).intro}
      </NText>
      <Notice tone="neutral">
        {`${autonomy.who_can_change.replace(/\.$/, "")}. Change this setting on the web; this screen only shows it.`}
      </Notice>
    </View>
  );
}

export function AiSettingsScreen(): React.JSX.Element {
  const router = useRouter();
  const read = useAutonomy();
  const autonomy = read.data;
  return (
    <ScreenShell title="AI settings">
      {read.isLoading ? (
        <View
          accessibilityLabel="Loading autonomy settings"
          style={{ gap: 10 }}
        >
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : read.isError && !autonomy ? (
        <View style={{ gap: 8 }}>
          <Notice tone="danger">
            {`Couldn’t load the autonomy settings. ${queryError(read.error)}`}
          </Notice>
          <Button variant="secondary" onPress={() => void read.refetch()}>
            Try again
          </Button>
        </View>
      ) : autonomy ? (
        <AutonomyCard autonomy={autonomy} />
      ) : null}
      <Button
        variant="secondary"
        icon="audit"
        onPress={() => router.push("/ask/activity" as never)}
      >
        See what Copilot has done
      </Button>
    </ScreenShell>
  );
}
