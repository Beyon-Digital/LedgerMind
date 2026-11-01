//! Configured single sign-on, with a clearly identified development preview.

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
import {
  Button,
  Illustration,
  Notice,
  NText,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { authConfigured } from "../lib/config";
import {
  authRequestConfig,
  exchangeCode,
  onAuthChange,
  readAccessToken,
  signOut,
} from "../lib/auth";
import { devAuthAvailable, requestEmailCode } from "../lib/email-auth";
import { clearWorkspace } from "../lib/workspace";
import { LogoMark } from "../components/shell";
import { LocalPairingForm } from "../components/LocalPairingForm";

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
  const [authError, setAuthError] = useState<string | null>(null);
  const [demoAvailable, setDemoAvailable] = useState<boolean | null>(null);
  const [pairing, setPairing] = useState(false);
  useEffect(() => {
    let cancelled = false;
    void devAuthAvailable().then((available) => {
      if (!cancelled) setDemoAvailable(available);
    });
    return () => {
      cancelled = true;
    };
  }, []);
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
    if (response?.type !== "success" || !request) return;
    let cancelled = false;
    void exchangeCode(request, response.params.code)
      .then(() => {
        if (!cancelled) router.replace("/home");
      })
      .catch(() => {
        if (!cancelled) {
          setAuthError(
            "This secure sign-in could not be completed. Start again to get a fresh connection.",
          );
          setSubmitting(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [response, request, router]);

  const startSignIn = async () => {
    if (submitting) return;
    setSubmitting(true);
    setAuthError(null);
    try {
      await signOut();
      clearWorkspace();
      const result = await promptAsync();
      if (result.type !== "success") {
        setAuthError(
          result.type === "cancel" || result.type === "dismiss"
            ? "Sign-in was cancelled. Try again when you’re ready."
            : "Your identity provider could not complete sign-in. Try again.",
        );
        setSubmitting(false);
      }
    } catch {
      setAuthError(
        "The secure sign-in window could not open. Check your connection and try again.",
      );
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
        contentInsetAdjustmentBehavior="automatic"
        keyboardShouldPersistTaps="handled"
      >
        <View style={styles.brand}>
          <View
            style={{
              flexDirection: "row",
              alignItems: "center",
              gap: 10,
              marginBottom: 20,
            }}
          >
            <LogoMark size={30} />
            <NText variant="smallMedium" color={colors.textPrimary}>
              LedgerMind
            </NText>
          </View>
          <Illustration name="security" width={208} />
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
            One secure connection to your workspace, documents, and team.
          </NText>
        </View>
        <View style={styles.actions}>
          {authConfigured() ? (
            <Button
              variant="primary"
              size="lg"
              block
              disabled={!request || submitting || sending || pairing}
              loading={submitting}
              onPress={startSignIn}
            >
              Continue with single sign-on
            </Button>
          ) : demoAvailable === false && !__DEV__ ? (
            <Notice tone="warning" title="Sign-in is unavailable">
              Ask your workspace administrator to enable single sign-on for this
              workspace.
            </Notice>
          ) : null}
          {authError ? (
            <Notice
              tone="warning"
              title="Sign-in didn’t finish"
              style={{ marginTop: 12 }}
            >
              {authError}
            </Notice>
          ) : null}
          {demoAvailable ? (
            <View style={{ gap: 12, marginTop: 24 }}>
              <Notice tone="info" title="Development preview">
                No email is sent. Use a work email and any six digits to open
                the development workspace.
              </Notice>
              <TextField
                value={email}
                onChangeText={setEmail}
                placeholder="you@company.com"
                accessibilityLabel="Work email"
                keyboardType="email-address"
                autoCapitalize="none"
                autoComplete="email"
                autoCorrect={false}
              />
              {emailError ? (
                <Notice tone="warning" title="Development sign-in">
                  {emailError}
                </Notice>
              ) : null}
              <Button
                variant="secondary"
                size="lg"
                block
                loading={sending}
                disabled={!email.trim() || sending || submitting || pairing}
                onPress={() => void sendCode()}
              >
                Continue to development preview
              </Button>
            </View>
          ) : null}
          {__DEV__ ? (
            <LocalPairingForm
              disabled={submitting || sending}
              onBusyChange={setPairing}
            />
          ) : null}
          <NText
            variant="caption"
            color={colors.textTertiary}
            style={{ marginTop: 18, textAlign: "center" }}
          >
            Your identity provider handles your credentials securely.
          </NText>
        </View>
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create({
  shell: { flex: 1, paddingHorizontal: 28 },
  brand: { alignItems: "center", paddingHorizontal: 4, paddingBottom: 32 },
  actions: { marginBottom: 12 },
});
