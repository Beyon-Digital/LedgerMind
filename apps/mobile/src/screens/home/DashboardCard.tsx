//! One card of the Home dashboard. A read that fails says so inside its own card
//! with a retry, so an older server without that read breaks nothing else.

import React from "react";
import { View } from "react-native";
import type { IconName } from "@finops/icons";
import { Button, CardShell, Notice, Skeleton } from "@finops/ui-native";

export function DashboardCard({
  icon,
  title,
  subtitle,
  loading,
  failed,
  onRetry,
  openLabel,
  onOpen,
  children,
}: {
  icon: IconName;
  title: string;
  subtitle?: string;
  loading: boolean;
  failed: boolean;
  onRetry: () => void;
  openLabel?: string;
  onOpen?: () => void;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <CardShell icon={icon} title={title} subtitle={subtitle}>
      {failed ? (
        <View style={{ gap: 8 }}>
          <Notice tone="warning">{`Couldn’t load ${title.toLowerCase()}.`}</Notice>
          <Button
            variant="secondary"
            accessibilityLabel={`Try again: ${title}`}
            onPress={onRetry}
          >
            Try again
          </Button>
        </View>
      ) : loading ? (
        <View accessibilityLabel={`Loading ${title.toLowerCase()}`}>
          <Skeleton height={44} />
        </View>
      ) : (
        <View style={{ gap: 6 }}>{children}</View>
      )}
      {openLabel && onOpen ? (
        <Button
          variant="ghost"
          size="sm"
          onPress={onOpen}
          // Pulled left by its own padding, so the words line up with the card's.
          style={{ alignSelf: "flex-start", marginTop: 8, marginLeft: -12 }}
        >
          {openLabel}
        </Button>
      ) : null}
    </CardShell>
  );
}
