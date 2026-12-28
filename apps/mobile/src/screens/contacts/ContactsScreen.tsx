//! Customers or vendors: the list, and the sheet that adds one. A contact with
//! a record of its own opens it; tax numbers, addresses and bank details are
//! kept there.

import React, { useEffect, useState } from "react";
import { Alert, View } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import {
  Button,
  DataCard,
  FormField,
  ListRow,
  Notice,
  NText,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { accountingApi, type Contact } from "../../lib/api";
import {
  duplicateReasons,
  createContact,
  findPartyDuplicates,
  partyRefusal,
} from "../../lib/contacts";
import { activeTenantId } from "../../lib/workspace";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { CommandSheet } from "../../components/command-sheet";
import { Disclosure } from "../../components/disclosure";
import { ScreenShell } from "../../components/shell";
import { decide, useEntryKey } from "../../lib/attempt-key";
import { recorded } from "../../lib/finance";

interface EditorState {
  contact: Contact | null;
  open: boolean;
}

function ContactEditor({
  contact: editing,
  open,
  kind,
  singular,
  onClose,
}: {
  contact: Contact | null;
  open: boolean;
  kind: "CUSTOMER" | "VENDOR";
  singular: string;
  onClose: () => void;
}): React.JSX.Element {
  const [name, setName] = useState(editing?.name ?? "");
  const [email, setEmail] = useState(editing?.email ?? "");
  const [phone, setPhone] = useState(editing?.phone ?? "");
  const [notes, setNotes] = useState(editing?.notes ?? "");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const router = useRouter();
  const tenant = useActiveTenant();
  // Look for similar records once typing pauses: a heads-up, never a block.
  const [probe, setProbe] = useState({ name: "", email: "" });
  const typedEmail = (email ?? "").trim();
  const typedName = name.trim();
  useEffect(() => {
    const timer = setTimeout(
      () => setProbe({ name: typedName, email: typedEmail }),
      300,
    );
    return () => clearTimeout(timer);
  }, [typedName, typedEmail]);
  const similar = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "similar", probe],
    enabled: !editing && (probe.name.length >= 2 || probe.email.includes("@")),
    queryFn: ({ signal }) => findPartyDuplicates(probe, { signal }),
  });
  const entry = useEntryKey("contact");
  const save = useMutation({
    meta: { success: `${singular} saved` },
    onError: (reason) => entry.settle(reason),
    mutationFn: (): Promise<unknown> =>
      editing
        ? accountingApi
            .updateContact(editing, { name, email, phone, notes }, entry.key())
            .then(recorded)
        : createContact({ kind, name, email, phone, notes }, entry.key()),
    onSuccess: () => {
      entry.settle();
      return queryClient.invalidateQueries({
        queryKey: workspaceKeys.contacts(activeTenantId() ?? "default"),
      });
    },
  });
  const submit = async () => {
    setError("");
    try {
      await save.mutateAsync();
      onClose();
      if (editing) return;
      // The next one is another contact.
      setName("");
      setEmail("");
      setPhone("");
      setNotes("");
    } catch (reason) {
      setError(
        reason instanceof Error
          ? reason.message
          : `${singular} could not be saved.`,
      );
    }
  };

  return (
    <CommandSheet
      open={open}
      title={
        editing
          ? `Edit ${singular.toLowerCase()}`
          : `New ${singular.toLowerCase()}`
      }
      confirm={editing ? "Save changes" : `Create ${singular.toLowerCase()}`}
      command={{
        start: () => void submit(),
        pending: save.isPending,
        error: error || null,
        unknown: false,
        clear: () => setError(""),
      }}
      onClose={onClose}
    >
      {(locked) => (
        <View>
          <FormField label="Name">
            <TextField
              value={name}
              onChangeText={setName}
              placeholder={kind === "CUSTOMER" ? "Ada Supplies" : "Bob Foundry"}
              editable={!locked}
              autoFocus
            />
          </FormField>
          <FormField label="Email">
            <TextField
              value={email ?? ""}
              onChangeText={setEmail}
              placeholder="Optional"
              keyboardType="email-address"
              autoCapitalize="none"
              autoCorrect={false}
              editable={!locked}
            />
          </FormField>
          <FormField label="Phone">
            <TextField
              value={phone ?? ""}
              onChangeText={setPhone}
              placeholder="Optional"
              keyboardType="phone-pad"
              editable={!locked}
            />
          </FormField>
          <Disclosure label="Notes" defaultOpen={Boolean(editing?.notes)}>
            <TextField
              accessibilityLabel="Notes"
              value={notes}
              onChangeText={setNotes}
              multiline
              editable={!locked}
            />
          </Disclosure>
          {similar.data?.length ? (
            <View style={{ marginTop: 8 }}>
              <Notice tone="warning">Similar records already exist.</Notice>
              {similar.data.map((match) => (
                <ListRow
                  key={match.party_id}
                  title={match.display_name}
                  subtitle={[
                    duplicateReasons(match.reasons),
                    match.status === "INACTIVE" ? "Inactive" : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                  onPress={() => {
                    onClose();
                    router.push(`/contacts/${match.party_id}` as never);
                  }}
                />
              ))}
            </View>
          ) : null}
        </View>
      )}
    </CommandSheet>
  );
}

export function ContactsScreen({
  kind,
  title,
  plural,
}: {
  kind: "CUSTOMER" | "VENDOR";
  title: string;
  plural: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const router = useRouter();
  // "+ New" lands here with `?new=1` to open the form straight away.
  const params = useLocalSearchParams<{ new?: string }>();
  const [editor, setEditor] = useState<EditorState>({
    contact: null,
    open: params?.new === "1",
  });
  const close = () => setEditor((s) => ({ ...s, open: false }));
  const [search, setSearch] = useState("");
  const contacts = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), kind],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.contacts({ kind, signal }),
  });
  const queryClient = useQueryClient();
  const deactivate = useMutation({
    mutationFn: (contact: Contact) =>
      decide(
        "commercial.party.deactivate",
        [tenant, contact.party_id, contact.row_version],
        (key) => accountingApi.deactivateContact(contact, key).then(recorded),
      ),
    onSuccess: () =>
      queryClient.invalidateQueries({
        queryKey: workspaceKeys.contacts(tenant),
      }),
  });
  const confirmDeactivate = (contact: Contact) =>
    Alert.alert(
      `Deactivate ${contact.name}?`,
      "They stop appearing as a payee or bill-to party. Their ledger history stays.",
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Deactivate",
          style: "destructive",
          onPress: () => deactivate.mutate(contact),
        },
      ],
    );

  const rows = (contacts.data?.contacts ?? []).filter(
    (c) => !search || c.name.toLowerCase().includes(search.toLowerCase()),
  );

  return (
    <ScreenShell
      route={kind === "VENDOR" ? "/purchases/vendors" : "/sales/customers"}
      title={title}
      headerAction={{
        icon: "plus",
        label: `New ${plural.slice(0, -1).toLowerCase()}`,
        onPress: () => setEditor({ contact: null, open: true }),
      }}
    >
      {deactivate.error ? (
        <Notice tone="danger">
          {`${deactivate.variables?.name ?? "That contact"} is still active. ${partyRefusal(deactivate.error)}`}
        </Notice>
      ) : null}
      <DataCard
        icon={kind === "VENDOR" ? "vendors" : "customers"}
        title={plural}
        loading={contacts.isLoading}
        error={contacts.error ? { message: queryError(contacts.error) } : null}
        onRetry={() => void contacts.refetch()}
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: `Search ${plural.toLowerCase()}…`,
        }}
        empty={{
          title: `No ${plural.toLowerCase()} yet`,
          action: (
            <Button
              variant="secondary"
              onPress={() => setEditor({ contact: null, open: true })}
            >
              {`New ${plural.slice(0, -1).toLowerCase()}`}
            </Button>
          ),
        }}
      >
        {rows.map((contact) => (
          <ListRow
            key={contact.id}
            initials={contact.name.slice(0, 2).toUpperCase()}
            title={contact.name}
            subtitle={contact.email ?? contact.phone ?? "No contact details"}
            status={{
              label: contact.is_active ? "Active" : "Inactive",
              tone: contact.is_active ? "success" : "neutral",
            }}
            // A contact's record opens; one never made a party can only be
            // edited in place.
            onPress={() =>
              contact.party_id != null
                ? router.push(`/contacts/${contact.party_id}` as never)
                : setEditor({ contact, open: true })
            }
            trailingBottom={
              contact.is_active && contact.party_id != null ? (
                <NText
                  variant="caption"
                  onPress={() => confirmDeactivate(contact)}
                  style={{ color: colors.dangerDefault, marginTop: 4 }}
                >
                  Deactivate
                </NText>
              ) : undefined
            }
          />
        ))}
      </DataCard>
      {/* The new one keeps what was typed, and its key, when it is put away. */}
      <ContactEditor
        contact={null}
        open={editor.open && editor.contact === null}
        kind={kind}
        singular={plural.slice(0, -1)}
        onClose={close}
      />
      {editor.contact ? (
        <ContactEditor
          key={`${editor.contact.id}-${editor.contact.row_version}`}
          contact={editor.contact}
          open={editor.open}
          kind={kind}
          singular={plural.slice(0, -1)}
          onClose={close}
        />
      ) : null}
    </ScreenShell>
  );
}
