//! screen.welcome (UX v2.0.1) — "Your workspace is ready." Lands after a
//! successful provisioning; the entity read shows the real workspace name.

import React, { useEffect, useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Button, NIcon, NText, useTheme } from "@finops/ui-native";
import { financeV2Api } from "@finops/api-client";

import { LogoMark } from "../components/shell";

export default function WelcomeScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const [workspaceName, setWorkspaceName] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void financeV2Api
      .entity()
      .then((entity) => {
        if (!cancelled) setWorkspaceName(entity.display_name ?? null);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <View
      style={[
        styles.shell,
        {
          backgroundColor: colors.bgBase,
          paddingTop: insets.top,
          paddingBottom: insets.bottom + 20,
        },
      ]}
    >
      <View style={styles.brand}>
        <View
          style={{
            width: 56,
            height: 56,
            borderRadius: 28,
            backgroundColor: colors.positiveSubtle,
            alignItems: "center",
            justifyContent: "center",
          }}
        >
          <NIcon name="check" size={26} color={colors.positiveDefault} />
        </View>
        <NText
          variant="title"
          color={colors.textPrimary}
          style={{ marginTop: 16 }}
        >
          Your workspace is ready.
        </NText>
        <NText
          variant="body"
          color={colors.textSecondary}
          style={{ marginTop: 8, textAlign: "center" }}
        >
          {workspaceName
            ? `${workspaceName} has its own books, taxes, and a clean chart — the opening balances stay untouched until you record them.`
            : "Your workspace has its own books, taxes, and a clean chart — the opening balances stay untouched until you record them."}
        </NText>
        <View style={{ marginTop: 22 }}>
          <LogoMark size={30} />
        </View>
      </View>
      <Button
        variant="primary"
        size="lg"
        block
        onPress={() => router.replace("/(app)/home" as never)}
      >
        Go to your books
      </Button>
    </View>
  );
}

const styles = StyleSheet.create({
  shell: { flex: 1, paddingHorizontal: 28, justifyContent: "space-between" },
  brand: {
    flex: 1,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 12,
  },
});
