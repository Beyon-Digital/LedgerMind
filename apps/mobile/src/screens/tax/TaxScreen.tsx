//! `screen.tax`: where tax work starts. One thing to do now, this month's GST or
//! the first registration, and a row for each of the rest.

import React from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { gstApi, indiaToday, taxV2Api } from "@finops/api-client";
import {
  Button,
  Card,
  IconChip,
  ListRow,
  NText,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { RecordSkeleton } from "../../components/skeletons";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { monthTitle } from "./gst-words";

function Next({
  title,
  detail,
  action,
  onPress,
}: {
  title: string;
  detail: string;
  action: string;
  onPress: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Card style={styles.next}>
      <IconChip icon="tax" size="xl" tone="accent" />
      <View style={styles.words}>
        <NText
          variant="title"
          accessibilityRole="header"
          color={colors.textPrimary}
        >
          {title}
        </NText>
        <NText variant="body" color={colors.textSecondary}>
          {detail}
        </NText>
      </View>
      <Button block size="lg" onPress={onPress}>
        {action}
      </Button>
    </Card>
  );
}

export function TaxScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const period = indiaToday().slice(0, 7);
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const gst = preferences.data?.country === "IN";
  const registrations = useQuery({
    queryKey: workspaceKeys.taxRegistrations(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) =>
      taxV2Api.registrations({ include_inactive: true }, { signal }),
  });
  const draft = useQuery({
    queryKey: ["lm", tenant, "gst-draft", period],
    enabled: gst,
    queryFn: ({ signal }) => gstApi.draft(period, { signal }),
  });
  const on = (registrations.data?.registrations ?? []).filter(
    (registration) => registration.is_active,
  );
  // Only a list that was read can say there is no registration yet.
  const first = registrations.data?.can_configure === true && on.length === 0;
  const open = (path: string) => () => router.push(path as never);
  const waiting = draft.data?.summary.needs_review ?? 0;

  if (preferences.isPending || registrations.isPending)
    return (
      <ScreenShell route="/tax" title="Tax">
        <RecordSkeleton label="Loading tax" />
      </ScreenShell>
    );
  return (
    <ScreenShell route="/tax" title={gst ? "GST" : "Tax"}>
      {first ? (
        <Next
          title={gst ? "Add your GSTIN" : "Add your tax number"}
          detail="So tax goes on your invoices and bills"
          action="Add registration"
          onPress={open("/tax/registrations?add=1")}
        />
      ) : gst ? (
        <Next
          title={monthTitle(period)}
          detail={
            !draft.data
              ? "Not started"
              : waiting > 0
                ? `${waiting} to check`
                : "Papers saved"
          }
          action={draft.data ? "Continue" : "Prepare GST"}
          onPress={open("/tax/prepare")}
        />
      ) : null}
      <Card style={styles.rows}>
        {gst && first ? (
          <ListRow
            icon="tax"
            title="Prepare GST"
            subtitle={monthTitle(period)}
            onPress={open("/tax/prepare")}
          />
        ) : null}
        {gst ? (
          <ListRow
            icon="calendar"
            title="Returns"
            subtitle="Due and filed"
            onPress={open("/tax/returns")}
          />
        ) : null}
        <ListRow
          icon="shield"
          title="Registrations"
          subtitle={
            on.length === 0
              ? "None yet"
              : on.length === 1
                ? on[0]!.registration_number || on[0]!.jurisdiction
                : `${on.length} on`
          }
          onPress={open("/tax/registrations")}
        />
        <ListRow
          icon="book"
          title="Tax rules"
          subtitle="Rates and forms in use"
          onPress={open("/tax/rules")}
        />
      </Card>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  next: { gap: 18, padding: 20 },
  words: { gap: 2 },
  rows: { paddingVertical: 4 },
});
