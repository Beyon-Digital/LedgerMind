//! screen.sign-in (UX v2.0.1) — email-first sign-in. The email-code path
//! runs through the `email-auth` transport seam: real against the dev
//! issuer, honestly unavailable elsewhere. SSO stays the production path.

import React, {
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
} from "react";
import {
  KeyboardAvoidingView,
  ScrollView,
  StyleSheet,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useRouter } from "expo-router";
import { useAuthRequest } from "expo-auth-session";
import { Button, Notice, NText, TextField, useTheme } from "@finops/ui-native";

import { authConfigured } from "../lib/config";
import {
  authRequestConfig,
  exchangeCode,
  onAuthChange,
  readAccessToken,
  signOut,
} from "../lib/auth";
import { requestEmailCode } from "../lib/email-auth";
import { clearWorkspace } from "../lib/workspace";
import { LogoMark } from "../components/shell";

export default function SignInScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const router = useRouter();
  const requestConfig = useMemo(authRequestConfig, []);
  const [request, response, promptAsync] = useAuthRequest(
    requestConfig!.config,
    requestConfig!.discoveryDoc,
  );
  const [submitting, setSubmitting] = useState(false);
  const [email, setEmail] = useState("");
  // Back-nav can land here with a live session (verify-code only replaces
  // itself) — a valid gate never sits under Home.
  const token = useSyncExternalStore(
    onAuthChange,
    readAccessToken,
    readAccessToken,
  );
  useEffect(() => {
    if (token) router.replace("/home");
  }, [token, router]);
  const [sending, setSending] = useState(false);
  const [emailError, setEmailError] = useState<string | null>(null);

  useEffect(() => {
    if (response?.type === "success" && request) {
      const code = response.params.code;
      void (async () => {
        try {
          await exchangeCode(request, code);
          router.replace("/home");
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

  const sendCode = async () => {
    const trimmed = email.trim();
    if (!/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(trimmed)) {
      setEmailError("Enter a valid email address — like name@company.com.");
      return;
    }
    setSending(true);
    setEmailError(null);
    try {
      const result = await requestEmailCode(trimmed);
      if (!result.delivered) {
        setEmailError(result.reason ?? "Email sign-in is unavailable.");
        return;
      }
      router.push({
        pathname: "/verify-code",
        params: { email: trimmed },
      } as never);
    } catch (e) {
      setEmailError(
        e instanceof Error ? e.message : "Could not send the code.",
      );
    } finally {
      setSending(false);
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
          flexGrow: 1,
          justifyContent: "space-between",
          paddingTop: insets.top + 28,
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
            Sign in to LedgerMind
          </NText>
          <NText
            variant="body"
            color={colors.textSecondary}
            style={{ marginTop: 6, textAlign: "center" }}
          >
            Enter your work email — we&apos;ll send a one-time code.
          </NText>
        </View>
        <View style={styles.actions}>
          <TextField
            value={email}
            onChangeText={setEmail}
            placeholder="you@company.com"
            keyboardType="email-address"
            autoCapitalize="none"
            autoComplete="email"
            autoCorrect={false}
            style={{ marginBottom: 10 }}
          />
          {emailError ? (
            <Notice
              tone="warning"
              title="Email sign-in"
              style={{ marginBottom: 10 }}
            >
              {emailError}
            </Notice>
          ) : null}
          <Button
            variant="primary"
            size="lg"
            block
            loading={sending}
            disabled={email.trim().length === 0}
            onPress={() => void sendCode()}
          >
            Continue with email
          </Button>
          {authConfigured() ? (
            <Button
              variant="secondary"
              size="lg"
              block
              style={{ marginTop: 10 }}
              disabled={!request || submitting}
              loading={submitting}
              onPress={startSignIn}
            >
              Single sign-on
            </Button>
          ) : (
            <NText
              variant="small"
              color={colors.textTertiary}
              style={{ marginTop: 10, textAlign: "center" }}
            >
              Set EXPO_PUBLIC_AUTH_ISSUER_URL and EXPO_PUBLIC_AUTH_CLIENT_ID to
              enable single sign-on.
            </NText>
          )}
        </View>
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create({
  shell: { flex: 1, paddingHorizontal: 28 },
  brand: { alignItems: "center", marginTop: 88, paddingHorizontal: 20 },
  actions: { marginBottom: 36 },
});
