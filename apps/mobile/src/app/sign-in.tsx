import React, { useEffect, useMemo, useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useAuthRequest } from "expo-auth-session";
import { Button, NText, useTheme } from "@finops/ui-native";

import { authConfigured } from "../lib/config";
import { authRequestConfig, exchangeCode, signOut } from "../lib/auth";
import { clearWorkspace } from "../lib/workspace";
import { LogoMark } from "../components/shell";

export default function SignInScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const requestConfig = useMemo(authRequestConfig, []);
  const [request, response, promptAsync] = useAuthRequest(
    requestConfig!.config,
    requestConfig!.discoveryDoc,
  );
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    if (response?.type === "success" && request) {
      const code = response.params.code;
      void (async () => {
        try {
          await exchangeCode(request, code);
          router.replace("/(app)/overview");
        } catch {
          /* stays on the gate */
        }
      })();
    }
  }, [response, request, router]);

  const startSignIn = async () => {
    setSubmitting(true);
    try {
      // A re-sign never rides on a previous workspace's caches.
      await signOut();
      clearWorkspace();
      const result = await promptAsync();
      if (!result || result.type !== "success") setSubmitting(false);
    } catch {
      setSubmitting(false);
    }
  };

  return (
    <View style={[styles.shell, { backgroundColor: colors.bgBase }]}>
      <View style={styles.brand}>
        <LogoMark size={44} />
        <NText variant="title" color={colors.textPrimary} style={{ marginTop: 14 }}>
          LedgerMind
        </NText>
        <NText
          variant="body"
          color={colors.textSecondary}
          style={{ marginTop: 6, textAlign: "center" }}
        >
          Money in, money out, and a copilot that writes the books with you.
        </NText>
      </View>
      <View style={styles.actions}>
        <Button
          variant="primary"
          size="lg"
          block
          disabled={!authConfigured() || !request || submitting}
          loading={submitting}
          onPress={startSignIn}
        >
          Sign in
        </Button>
        {!authConfigured() ? (
          <NText
            variant="small"
            color={colors.textTertiary}
            style={{ marginTop: 10, textAlign: "center" }}
          >
            Set EXPO_PUBLIC_AUTH_ISSUER_URL and EXPO_PUBLIC_AUTH_CLIENT_ID to
            enable sign-in.
          </NText>
        ) : (
          <NText
            variant="small"
            color={colors.textTertiary}
            style={{ marginTop: 10, textAlign: "center" }}
          >
            Single sign-on via your LedgerMind workspace.
          </NText>
        )}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  shell: { flex: 1, justifyContent: "space-between", padding: 28 },
  brand: { alignItems: "center", marginTop: 140, paddingHorizontal: 20 },
  actions: { marginBottom: 36 },
});
