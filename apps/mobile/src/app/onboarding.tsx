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
import { useNavigation, useRouter } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useSyncExternalStore } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  Button,
  FormField,
  IconButton,
  Notice,
  NText,
  Segmented,
  TextField,
  useTheme,
} from "@finops/ui-native";
import { countryDefaults, financeV2Api } from "@finops/api-client";

import { onAuthChange, readAccessToken } from "../lib/auth";
import { forgetWorkspaceList } from "../lib/query";
import { selectWorkspace } from "../lib/workspace";
import {
  CountryPicker,
  CurrencyPicker,
  YearStartPicker,
} from "../components/business-pickers";
import { HomeSkeleton } from "../components/skeletons";
import { decide } from "../lib/attempt-key";

type Phase = "form" | "provisioning" | "offline" | "failed";

export default function OnboardingScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  // Not the router's own answer: on the first draw it is still the page before.
  const hasBack = useNavigation().canGoBack();
  const client = useQueryClient();
  const insets = useSafeAreaInsets();
  const token = useSyncExternalStore(
    onAuthChange,
    readAccessToken,
    readAccessToken,
  );

  const [name, setName] = useState("");
  const [country, setCountry] = useState("IN");
  // Null until the person picks one: the country decides, and a picked value
  // stays when the country changes afterwards.
  const [pickedCurrency, setPickedCurrency] = useState<string | null>(null);
  const [pickedMonth, setPickedMonth] = useState<number | null>(null);
  const defaults = countryDefaults(country);
  const currency = pickedCurrency ?? defaults.currency;
  const fiscalMonth = pickedMonth ?? defaults.yearStartMonth;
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
        // Still "submitting": the form must not flash by on the way out.
        router.replace("/welcome" as never);
        return;
      } else if (op.state === "FAILED") {
        setPhase("failed");
        setError(
          [op.failure_code, op.failure_detail].filter(Boolean).join(" — ") ||
            "Provisioning failed.",
        );
      } else {
        setPhase("provisioning");
      }
      setSubmitting(false);
    } catch (e) {
      setPhase("failed");
      setError(
        e instanceof Error ? e.message : "Workspace could not be created.",
      );
      setSubmitting(false);
    }
  };

  if (submitting || phase === "provisioning")
    return (
      <HomeSkeleton
        label="Setting up your workspace"
        title="Setting up your workspace"
      />
    );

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
          {hasBack ? (
            <IconButton
              icon="back"
              variant="ghost"
              accessibilityLabel="Back"
              onPress={() => router.back()}
              style={styles.back}
            />
          ) : null}
          <NText
            accessibilityRole="header"
            variant="title"
            color={colors.textPrimary}
          >
            Set up your business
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
        ) : (
          <View style={{ flex: 1 }}>
            <FormField label="Business or workspace name">
              <TextField
                value={name}
                onChangeText={setName}
                placeholder="Aster Studio"
                accessibilityLabel="Business or workspace name"
                autoFocus
              />
            </FormField>
            <CountryPicker value={country} onChange={setCountry} />
            <CurrencyPicker value={currency} onChange={setPickedCurrency} />
            <YearStartPicker value={fiscalMonth} onChange={setPickedMonth} />
            <NText
              variant="label"
              color={colors.textSecondary}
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
              disabled={name.trim().length === 0}
              onPress={() => void submit()}
            >
              Create workspace
            </Button>
          </View>
        )}
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create({
  shell: { flex: 1, paddingHorizontal: 24 },
  header: { gap: 10, marginBottom: 22 },
  back: { alignSelf: "flex-start", marginLeft: -10 },
});
