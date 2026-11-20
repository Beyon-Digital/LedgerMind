import React, { useState } from "react";
import { Alert } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  DataCard,
  FormField,
  ListRow,
  NText,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { accountingApi, type Contact } from "../../lib/api";
import { activeTenantId } from "../../lib/workspace";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { AskCopilotButton } from "../../components/ask-copilot-button";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";

interface EditorState {
  contact: Contact | null;
  open: boolean;
}

function ContactEditor({
  state,
  kind,
  singular,
  onClose,
}: {
  state: EditorState;
  kind: "CUSTOMER" | "VENDOR";
  singular: string;
  onClose: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const editing = state.contact;
  const [name, setName] = useState(editing?.name ?? "");
  const [email, setEmail] = useState(editing?.email ?? "");
  const [phone, setPhone] = useState(editing?.phone ?? "");
  const [notes, setNotes] = useState(editing?.notes ?? "");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const save = useMutation({
    mutationFn: () =>
      editing
        ? accountingApi.updateContact(editing, { name, email, phone, notes })
        : accountingApi.createContact({ kind, name, email, phone, notes }),
    onSuccess: () =>
      queryClient.invalidateQueries({
        queryKey: workspaceKeys.contacts(activeTenantId() ?? "default"),
      }),
  });
  const submit = async () => {
    setError("");
    try {
      await save.mutateAsync();
      onClose();
    } catch (reason) {
      setError(
        reason instanceof Error
          ? reason.message
          : `${singular} could not be saved.`,
      );
    }
  };

  return (
    <Sheet
      open={state.open}
      title={
        editing
          ? `Edit ${singular.toLowerCase()}`
          : `New ${singular.toLowerCase()}`
      }
      subtitle={
        editing
          ? `Updates ${editing.name}'s ${singular.toLowerCase()} record.`
          : `Adds a ${singular.toLowerCase()} record to this workspace.`
      }
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onPress={onClose}>
            Cancel
          </Button>
          <Button onPress={() => void submit()} loading={save.isPending}>
            {editing ? "Save changes" : `Create ${singular.toLowerCase()}`}
          </Button>
        </>
      }
    >
      <AskCopilotButton
        record={
          editing?.party_id
            ? { kind: "party", id: editing.party_id, label: editing.name }
            : null
        }
        beforeOpen={onClose}
      />
      <FormField label="Name">
        <TextField
          value={name}
          onChangeText={setName}
          placeholder={kind === "CUSTOMER" ? "Ada Supplies" : "Bob Foundry"}
          autoFocus
        />
      </FormField>
      <FormField label="Email">
        <TextField
          value={email ?? ""}
          onChangeText={setEmail}
          placeholder="billing@example.com"
          keyboardType="email-address"
          autoCapitalize="none"
        />
      </FormField>
      <FormField label="Phone">
        <TextField
          value={phone ?? ""}
          onChangeText={setPhone}
          placeholder="+1 555 0100"
          keyboardType="phone-pad"
        />
      </FormField>
      <FormField label="Notes">
        <TextField
          value={notes}
          onChangeText={setNotes}
          placeholder="Payment terms, context…"
        />
      </FormField>
      {error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {error}
        </NText>
      ) : null}
    </Sheet>
  );
}

export function ContactsScreen({
  kind,
  title,
  plural,
  description,
}: {
  kind: "CUSTOMER" | "VENDOR";
  title: string;
  plural: string;
  description: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const [editor, setEditor] = useState<EditorState>({
    contact: null,
    open: false,
  });
  const [search, setSearch] = useState("");
  const contacts = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), kind],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.contacts({ kind, signal }),
  });
  const queryClient = useQueryClient();
  const deactivate = useMutation({
    mutationFn: (contact: Contact) => accountingApi.deactivateContact(contact),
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
    <ScreenShell title={title}>
      <Button
        icon="plus"
        onPress={() => setEditor({ contact: null, open: true })}
        block
      >
        New {plural.slice(0, -1).toLowerCase()}
      </Button>
      <DataCard
        title={plural}
        subtitle={description}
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
          body: `Add your first ${plural.slice(0, -1).toLowerCase()} to keep their details beside the ledger.`,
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
            onPress={() => setEditor({ contact, open: true })}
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
      <ContactEditor
        state={editor}
        kind={kind}
        singular={plural.slice(0, -1)}
        onClose={() => setEditor((s) => ({ ...s, open: false }))}
      />
    </ScreenShell>
  );
}
