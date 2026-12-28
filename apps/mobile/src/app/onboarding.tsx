//! screen.onboarding (UX v2.0.1) — "Set up your business" on native.
//! Submit posts `meta.provision_company` and polls the operation — ACTIVE
//! lands on screen.welcome; FAILED renders the server's failure verbatim.

import React, { useEffect, useState } from "react";
import {
  KeyboardAvoidingView,
  ScrollView,
  StyleSheet,
  View,
} from "react-native";
import { useRouter } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useSyncExternalStore } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Choice,
  Illustration,
  Notice,
  NText,
  Segmented,
  Spinner,
  TextField,
  useTheme,
} from "@finops/ui-native";
import { financeV2Api } from "@finops/api-client";

import { onAuthChange, readAccessToken } from "../lib/auth";
import { forgetWorkspaceList } from "../lib/query";
import { selectWorkspace } from "../lib/workspace";
import { LogoMark } from "../components/shell";
import { decide } from "../lib/attempt-key";

const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
] as const;

const CURRENCIES = ["INR", "USD", "EUR", "GBP", "AED", "SGD"] as const;
const COUNTRIES: ReadonlyArray<[string, string]> = [
  ["IN", "India"],
  ["US", "United States"],
  ["GB", "United Kingdom"],
  ["AU", "Australia"],
  ["AE", "United Arab Emirates"],
  ["SG", "Singapore"],
];

type Phase = "form" | "provisioning" | "offline" | "failed";

export default function OnboardingScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const client = useQueryClient();
  const insets = useSafeAreaInsets();
  const token = useSyncExternalStore(
    onAuthChange,
    readAccessToken,
    readAccessToken,
  );

  const [name, setName] = useState("");
  const [country, setCountry] = useState("IN");
  const [currency, setCurrency] = useState("INR");
  const [fiscalMonth, setFiscalMonth] = useState(1);
  const [businessType, setBusinessType] = useState<"service" | "retail">(
    "service",
  );
  const [phase, setPhase] = useState<Phase>("form");
  const [error, setError] = useState<string | null>(null);
  const [operationId, setOperationId] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  // Provisioning is catalog-level but authenticated — without a session the
  // screen can't submit, so route back through sign-in.
  useEffect(() => {
    if (!token) router.replace("/sign-in");
  }, [token, router]);

  useEffect(() => {
    if (!operationId || phase !== "provisioning") return;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      try {
        const op = await financeV2Api.provisioningOperation(operationId);
        if (cancelled) return;
        if (op.state === "ACTIVE") {
          // The session's token context doesn't follow provisioning — bind
          // the active workspace to the new tenant before landing on welcome.
          forgetWorkspaceList(client);
          if (op.result_tenant_id) selectWorkspace(op.result_tenant_id);
          router.replace("/welcome" as never);
          return;
        }
        if (op.state === "FAILED") {
          setPhase("failed");
          setError(
            [op.failure_code, op.failure_detail].filter(Boolean).join(" — ") ||
              "Provisioning failed.",
          );
          return;
        }
        timer = setTimeout(() => void poll(), 1200);
      } catch (e) {
        if (!cancelled) {
          setPhase("offline");
          setError(e instanceof Error ? e.message : "Provisioning failed.");
        }
      }
    };
    void poll();
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [operationId, phase, router, client]);

  const submit = async () => {
    if (!name.trim() || submitting) return;
    setSubmitting(true);
    setError(null);
    try {
      const payload = {
        organization: { kind: "new" as const, name: name.trim() },
        entity_display_name: name.trim(),
        preferences: {
          base_currency: currency,
          country,
          fiscal_year_start_month: fiscalMonth,
          business_type: businessType,
        },
        accounting_timezone:
          Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
      };
      const op = await decide("meta.provision_company", payload, (key) =>
        financeV2Api.provisionCompany(payload, key),
      );
      setOperationId(op.id);
      if (op.state === "ACTIVE") {
        forgetWorkspaceList(client);
        if (op.result_tenant_id) selectWorkspace(op.result_tenant_id);
        router.replace("/welcome" as never);
      } else if (op.state === "FAILED") {
        setPhase("failed");
        setError(
          [op.failure_code, op.failure_detail].filter(Boolean).join(" — ") ||
            "Provisioning failed.",
        );
      } else {
        setPhase("provisioning");
      }
    } catch (e) {
      setPhase("failed");
      setError(
        e instanceof Error ? e.message : "Workspace could not be created.",
      );
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <KeyboardAvoidingView
      behavior="padding"
      style={[
        styles.shell,
        {
          backgroundColor: colors.bgBase,
          paddingTop: insets.top + 12,
          paddingBottom: insets.bottom + 20,
        },
      ]}
    >
      <ScrollView
        contentInsetAdjustmentBehavior="automatic"
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={{ flexGrow: 1 }}
      >
        <View style={styles.header}>
          <LogoMark size={30} />
          <View style={{ alignItems: "center", marginVertical: 12 }}>
            <Illustration name="welcome" width={160} />
          </View>
          <NText
            variant="caption"
            color={colors.textTertiary}
            style={{ marginTop: 10 }}
          >
            Set up your business
          </NText>
          <NText
            variant="title"
            color={colors.textPrimary}
            style={{ marginTop: 6 }}
          >
            Tell us about the business.
          </NText>
          <NText
            variant="body"
            color={colors.textSecondary}
            style={{ marginTop: 6 }}
          >
            We&apos;ll create a clean chart of accounts and keep these choices
            editable as you grow.
          </NText>
        </View>
        {phase === "offline" ? (
          <View style={{ gap: 14 }}>
            <Notice tone="warning" title="We lost the connection">
              Your setup request is saved. Reconnect to check its progress
              without creating another workspace.
            </Notice>
            <Button
              block
              onPress={() => {
                setError(null);
                setPhase("provisioning");
              }}
            >
              Check setup progress
            </Button>
          </View>
        ) : phase === "provisioning" ? (
          <View style={styles.provisioning}>
            <Spinner size="large" />
            <NText
              variant="body"
              color={colors.textSecondary}
              style={{ marginTop: 14, textAlign: "center" }}
            >
              Provisioning your workspace — books, taxes, and the chart are
              being prepared.
            </NText>
          </View>
        ) : (
          <View style={{ flex: 1 }}>
            <NText
              variant="small"
              color={colors.textTertiary}
              style={{ marginBottom: 6 }}
            >
              Business or workspace name
            </NText>
            <TextField
              value={name}
              onChangeText={setName}
              placeholder="Aster Studio"
              accessibilityLabel="Business or workspace name"
              autoFocus
              style={{ marginBottom: 16 }}
            />
            <NText
              variant="small"
              color={colors.textTertiary}
              style={{ marginBottom: 6 }}
            >
              Country
            </NText>
            <View style={{ gap: 6, marginBottom: 16 }}>
              {COUNTRIES.map(([code, label]) => (
                <Choice
                  key={code}
                  title={label}
                  selected={country === code}
                  onPress={() => setCountry(code)}
                />
              ))}
            </View>
            <NText
              variant="small"
              color={colors.textTertiary}
              style={{ marginBottom: 6 }}
            >
              Base currency
            </NText>
            <View style={{ gap: 6, marginBottom: 16 }}>
              {CURRENCIES.map((c) => (
                <Choice
                  key={c}
                  title={c}
                  selected={currency === c}
                  onPress={() => setCurrency(c)}
                />
              ))}
            </View>
            <NText
              variant="small"
              color={colors.textTertiary}
              style={{ marginBottom: 6 }}
            >
              Financial year starts
            </NText>
            <View style={{ gap: 6, marginBottom: 16 }}>
              {MONTHS.map((label, index) => (
                <Choice
                  key={label}
                  title={label}
                  selected={fiscalMonth === index + 1}
                  onPress={() => setFiscalMonth(index + 1)}
                />
              ))}
            </View>
            <NText
              variant="small"
              color={colors.textTertiary}
              style={{ marginBottom: 6 }}
            >
              What does the business sell?
            </NText>
            <View
              role="group"
              accessibilityLabel="What does the business sell?"
            >
              <Segmented
                value={businessType}
                onChange={(v) => setBusinessType(v as "service" | "retail")}
                options={[
                  { value: "service", label: "Services", icon: "tool" },
                  { value: "retail", label: "Products", icon: "package" },
                ]}
              />
            </View>
            {error ? (
              <Notice
                tone="danger"
                title="Setup didn't finish"
                style={{ marginTop: 14 }}
              >
                {error}
              </Notice>
            ) : null}
            <Button
              variant="primary"
              size="lg"
              block
              style={{ marginTop: 18 }}
              loading={submitting}
              disabled={name.trim().length === 0}
              onPress={() => void submit()}
            >
              Create workspace
            </Button>
            <NText
              variant="caption"
              color={colors.textTertiary}
              style={{ marginTop: 10, textAlign: "center" }}
            >
              You can invite your team after setup.
            </NText>
          </View>
        )}
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create({
  shell: { flex: 1, paddingHorizontal: 24 },
  header: { marginBottom: 20 },
  provisioning: { flex: 1, alignItems: "center", justifyContent: "center" },
});
