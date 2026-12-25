/** Development preview code entry. No verification email is sent. */

import React, { useEffect, useState } from "react";
import {
  KeyboardAvoidingView,
  ScrollView,
  StyleSheet,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useLocalSearchParams, useRouter } from "expo-router";
import {
  Button,
  Illustration,
  Notice,
  NText,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { acceptToken } from "../lib/auth";
import {
  EmailAuthUnavailable,
  devAuthAvailable,
  verifyEmailCode,
} from "../lib/email-auth";
import { LogoMark } from "../components/shell";

export default function VerifyCodeScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const router = useRouter();
  const { email } = useLocalSearchParams<{ email?: string }>();
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [demoAvailable, setDemoAvailable] = useState<boolean | null>(null);
  useEffect(() => {
    let cancelled = false;
    void devAuthAvailable().then((available) => {
      if (!cancelled) setDemoAvailable(available);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!email) router.replace("/sign-in");
  }, [email, router]);

  const submit = async () => {
    if (!email || busy) return;
    setBusy(true);
    setError(null);
    try {
      const { token } = await verifyEmailCode(email, code.trim());
      await acceptToken(token);
      router.replace("/home");
    } catch (e) {
      setError(
        e instanceof EmailAuthUnavailable
          ? e.reason
          : e instanceof Error
            ? e.message
            : "The code could not be verified.",
      );
      setBusy(false);
    }
  };

  return (
    <KeyboardAvoidingView
      style={[styles.shell, { backgroundColor: colors.bgBase }]}
      behavior="padding"
      keyboardVerticalOffset={0}
    >
      <ScrollView
        style={{ flex: 1 }}
        contentContainerStyle={{
          paddingTop: insets.top + 28,
          flexGrow: 1,
          justifyContent: "space-between",
          paddingBottom: insets.bottom + 28,
        }}
        contentInsetAdjustmentBehavior="automatic"
        keyboardShouldPersistTaps="handled"
      >
        <View style={styles.brand}>
          <LogoMark size={30} />
          <Illustration name="security" width={176} />
          <NText
            variant="title"
            color={colors.textPrimary}
            style={{ marginTop: 14 }}
          >
            Open the development workspace
          </NText>
          <NText
            variant="body"
            color={colors.textSecondary}
            style={{ marginTop: 6, textAlign: "center" }}
          >
            This preview uses {email ?? "your email"}. No verification email is
            sent. Enter any six digits to continue.
          </NText>
        </View>
        <View style={styles.actions}>
          {demoAvailable === false ? (
            <Notice tone="warning" title="Preview sign-in is unavailable">
              Use single sign-on to connect to this workspace.
            </Notice>
          ) : null}
          {demoAvailable ? (
            <TextField
              value={code}
              onChangeText={(v) => setCode(v.replaceAll(/\D/g, "").slice(0, 6))}
              placeholder="000000"
              keyboardType="number-pad"
              accessibilityLabel="Development code"
              autoComplete="off"
              maxLength={6}
              style={{
                textAlign: "center",
                letterSpacing: 6,
                marginBottom: 10,
              }}
            />
          ) : null}
          {error ? (
            <Notice
              tone="danger"
              title="Verification failed"
              style={{ marginBottom: 10 }}
            >
              {error}
            </Notice>
          ) : null}
          {demoAvailable ? (
            <Button
              variant="primary"
              size="lg"
              block
              loading={busy}
              disabled={code.length !== 6 || busy}
              onPress={() => void submit()}
            >
              Open development workspace
            </Button>
          ) : null}
          <View
            style={{
              flexDirection: "row",
              justifyContent: "center",
              gap: 20,
              marginTop: 14,
            }}
          >
            <Button
              variant="ghost"
              size="sm"
              disabled={busy}
              onPress={() => router.replace("/sign-in")}
            >
              Back to sign-in options
            </Button>
          </View>
        </View>
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create({
  shell: { flex: 1, paddingHorizontal: 28 },
  brand: { alignItems: "center", paddingHorizontal: 4, gap: 12 },
  actions: {
    marginBottom: 12,
    marginTop: 28,
    width: "100%",
    maxWidth: 480,
    alignSelf: "center",
  },
});
