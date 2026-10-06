//! screen.verify-code (UX v2.0.1) — the one-time code entry. Verifies via
//! the `email-auth` seam (dev issuer or an honest unavailable state) and
//! lands on the home tab; never a fake token.

import React, { useEffect, useState } from "react";
import {
  KeyboardAvoidingView,
  Platform,
  ScrollView,
  StyleSheet,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useLocalSearchParams, useRouter } from "expo-router";
import { Button, Notice, NText, TextField, useTheme } from "@finops/ui-native";

import { acceptToken } from "../lib/auth";
import {
  EmailAuthUnavailable,
  requestEmailCode,
  verifyEmailCode,
} from "../lib/email-auth";
import { LogoMark } from "../components/shell";

export default function VerifyCodeScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const router = useRouter();
  const { email } = useLocalSearchParams<{ email?: string }>();
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState<"verify" | "resend" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [resent, setResent] = useState(false);

  useEffect(() => {
    if (!email) router.replace("/sign-in");
  }, [email, router]);

  const submit = async () => {
    if (!email) return;
    setBusy("verify");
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
      setBusy(null);
    }
  };

  const resend = async () => {
    if (!email) return;
    setBusy("resend");
    setResent(false);
    setError(null);
    try {
      const result = await requestEmailCode(email);
      setResent(result.delivered);
      if (!result.delivered)
        setError(result.reason ?? "Could not resend the code.");
    } finally {
      setBusy(null);
    }
  };

  return (
    <KeyboardAvoidingView
      style={[styles.shell, { backgroundColor: colors.bgBase }]}
      behavior={Platform.OS === "ios" ? "padding" : "height"}
      keyboardVerticalOffset={0}
    >
      <ScrollView
        style={{
          paddingTop: insets.top + 28,
        }}
        contentContainerStyle={{
          flexGrow: 1,
          justifyContent: "space-between",
          paddingBottom: insets.bottom + 28,
        }}
        keyboardShouldPersistTaps="handled"
      >
        <View style={styles.brand}>
          <LogoMark size={44} />
          <NText
            variant="title"
            color={colors.textPrimary}
            style={{ marginTop: 14 }}
          >
            Check your email
          </NText>
          <NText
            variant="body"
            color={colors.textSecondary}
            style={{ marginTop: 6, textAlign: "center" }}
          >
            We sent a 6-digit code to {email ?? "your email"} — enter it below
            to sign in.
          </NText>
        </View>
        <View style={styles.actions}>
          <TextField
            value={code}
            onChangeText={(v) => setCode(v.replaceAll(/\D/g, "").slice(0, 6))}
            placeholder="000000"
            keyboardType="number-pad"
            autoComplete="sms-otp"
            maxLength={6}
            style={{ textAlign: "center", letterSpacing: 6, marginBottom: 10 }}
          />
          {error ? (
            <Notice
              tone="danger"
              title="Verification failed"
              style={{ marginBottom: 10 }}
            >
              {error}
            </Notice>
          ) : null}
          {resent ? (
            <Notice
              tone="positive"
              title="Code resent"
              style={{ marginBottom: 10 }}
            >
              A fresh code is on its way to {email}.
            </Notice>
          ) : null}
          <Button
            variant="primary"
            size="lg"
            block
            loading={busy === "verify"}
            disabled={code.length !== 6}
            onPress={() => void submit()}
          >
            Verify and sign in
          </Button>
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
              loading={busy === "resend"}
              onPress={() => void resend()}
            >
              Resend code
            </Button>
            <Button variant="ghost" size="sm" onPress={() => router.back()}>
              Different email
            </Button>
          </View>
        </View>
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create({
  shell: { flex: 1, paddingHorizontal: 28 },
  brand: { alignItems: "center", marginTop: 88, paddingHorizontal: 20 },
  actions: { marginBottom: 36, marginTop: 28 },
});
