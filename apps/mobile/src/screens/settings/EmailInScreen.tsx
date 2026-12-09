//! Settings > Email-in: the workspace's own address for supplier bills and the
//! senders whose mail it accepts. Only a person who manages documents can read
//! or change them; the server refuses these commands on every AI surface.

import React, { useState } from "react";
import { Alert, Share, View } from "react-native";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  ErrorState,
  FormField,
  NativeButton,
  NativeForm,
  NativeHost,
  NativeRow,
  NativeSection,
  Notice,
  RowSkeleton,
  TextField,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import {
  InboundEmailError,
  addInboundSender,
  isForbidden,
  looksLikeAddress,
  newAttempt,
  removeInboundSender,
  replaceInboundAddress,
  settingsKeys,
  useInboundEmail,
  type InboundFailure,
} from "../../lib/settings";
import { useActiveTenant } from "../../lib/ui-hooks";

const PROBLEM: Record<InboundFailure, string> = {
  forbidden:
    "You don’t have permission to change this. Ask a workspace owner for access.",
  invalid: "Enter one email address, like ap@supplier.com.",
  gone: "That sender was already removed. The list is up to date.",
  failed: "Could not save this. Nothing was changed, so you can try again.",
};

const problemOf = (e: unknown): string =>
  PROBLEM[e instanceof InboundEmailError ? e.kind : "failed"];

export function EmailInScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const settings = useInboundEmail();
  const [draft, setDraft] = useState("");
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [problem, setProblem] = useState("");
  // One attempt id per press, kept across a retry of that same press.
  const [addAttempt, setAddAttempt] = useState(newAttempt);

  const refresh = () =>
    client.invalidateQueries({
      queryKey: settingsKeys.inboundEmail(tenant),
    });

  const add = useMutation({
    meta: { success: "Sender added" },
    mutationFn: (address: string) => addInboundSender(address, addAttempt),
    onMutate: () => {
      setProblem("");
      setFieldError(null);
    },
    onSuccess: () => {
      setDraft("");
      setAddAttempt(newAttempt());
    },
    onError: (e) => {
      if (e instanceof InboundEmailError && e.kind === "invalid")
        setFieldError(problemOf(e));
      else setProblem(problemOf(e));
    },
    onSettled: () => refresh(),
  });
  const remove = useMutation({
    meta: { success: "Sender removed" },
    mutationFn: (address: string) => removeInboundSender(address, newAttempt()),
    onMutate: () => setProblem(""),
    onError: (e) => setProblem(problemOf(e)),
    onSettled: () => refresh(),
  });
  const replace = useMutation({
    meta: { success: "New address created" },
    mutationFn: () => replaceInboundAddress(newAttempt()),
    onMutate: () => setProblem(""),
    onError: (e) => setProblem(problemOf(e)),
    onSettled: () => refresh(),
  });

  const confirmReplace = () =>
    Alert.alert(
      "Replace your address?",
      "Mail to the old address is refused.",
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Replace address",
          style: "destructive",
          onPress: () => replace.mutate(),
        },
      ],
    );
  const confirmRemove = (address: string) =>
    Alert.alert("Remove this sender?", address, [
      { text: "Cancel", style: "cancel" },
      {
        text: "Remove",
        style: "destructive",
        onPress: () => remove.mutate(address),
      },
    ]);

  const submit = () => {
    if (!looksLikeAddress(draft)) {
      setFieldError(PROBLEM.invalid);
      return;
    }
    add.mutate(draft.trim());
  };

  const data = settings.data;
  const address = data?.route?.address ?? null;

  return (
    <ScreenShell
      route="/settings/email-in"
      title="Email-in"
      scroll={false}
      bleed
    >
      {settings.isPending ? (
        <View
          accessibilityLabel="Loading email-in"
          style={{ padding: 16, gap: 10 }}
        >
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : settings.isError && isForbidden(settings.error) ? (
        <EmptyState
          icon="shield"
          title="Only document managers can change email-in."
        />
      ) : settings.isError || !data ? (
        <ErrorState
          title="We couldn't load email-in."
          onRetry={() => void settings.refetch()}
        />
      ) : !data.enabled ? (
        <EmptyState icon="mail" title="Email-in isn’t available." />
      ) : (
        <>
          <View style={{ paddingHorizontal: 16 }}>
            {problem ? (
              <Notice tone="danger" style={{ marginBottom: 12 }}>
                {problem}
              </Notice>
            ) : null}
            <FormField label="Sender email">
              <TextField
                accessibilityLabel="Sender email"
                value={draft}
                invalid={!!fieldError}
                autoCapitalize="none"
                autoCorrect={false}
                keyboardType="email-address"
                onChangeText={(text) => {
                  setDraft(text);
                  setFieldError(null);
                }}
                onSubmitEditing={submit}
              />
              {fieldError ? (
                <Notice tone="danger" style={{ marginTop: 8 }}>
                  {fieldError}
                </Notice>
              ) : null}
            </FormField>
            <Button
              variant={address ? "primary" : "secondary"}
              loading={add.isPending}
              disabled={draft.trim() === ""}
              onPress={submit}
              style={{ marginBottom: 8 }}
            >
              Add sender
            </Button>
          </View>
          <NativeHost>
            <NativeForm>
              <NativeSection title="Your address">
                {address ? (
                  <>
                    <NativeRow
                      title={address}
                      subtitle="Forward supplier bills here."
                    />
                    <NativeButton
                      variant="plain"
                      label="Share address"
                      onPress={() => void Share.share({ message: address })}
                    />
                    <NativeButton
                      variant="plain"
                      label="Replace address"
                      disabled={replace.isPending}
                      onPress={confirmReplace}
                    />
                  </>
                ) : (
                  <>
                    <NativeRow title="No email-in address yet." />
                    <NativeButton
                      label="Create address"
                      disabled={replace.isPending}
                      onPress={() => replace.mutate()}
                    />
                  </>
                )}
              </NativeSection>
              <NativeSection title="Verified senders">
                {data.senders.length === 0 ? (
                  <NativeRow title="No verified senders yet." />
                ) : (
                  data.senders.map((sender) => (
                    <NativeRow
                      key={sender.sender_id}
                      title={sender.address}
                      value={
                        remove.isPending && remove.variables === sender.address
                          ? "Removing…"
                          : "Remove"
                      }
                      tone="danger"
                      onPress={
                        remove.isPending
                          ? undefined
                          : () => confirmRemove(sender.address)
                      }
                    />
                  ))
                )}
              </NativeSection>
            </NativeForm>
          </NativeHost>
        </>
      )}
    </ScreenShell>
  );
}
