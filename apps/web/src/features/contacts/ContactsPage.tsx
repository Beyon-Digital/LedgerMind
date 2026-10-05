import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Button,
  DataCard,
  FormField,
  Modal,
  PageHeader,
  RecordRow,
  Surface,
  Text,
  TextField,
} from "@finops/ui";
import { activeTenantId } from "../../lib/active-workspace";
import { stale, workspaceKeys } from "../../lib/query";
import { accountingApi, type Contact } from "../../lib/accounting-api";
import { queryError } from "../../lib/ui-hooks";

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
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setError("");
    try {
      await save.mutateAsync();
      onClose();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : `${singular} could not be saved.`);
    }
  };
  return (
    <Modal
      open={state.open}
      title={editing ? `Edit ${singular.toLowerCase()}` : `New ${singular.toLowerCase()}`}
      description={
        editing
          ? `Updates ${editing.name}'s ${singular.toLowerCase()} record.`
          : `Adds a ${singular.toLowerCase()} record to this workspace.`
      }
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form="contact-editor-form" loading={save.isPending}>
            {editing ? "Save changes" : `Create ${singular.toLowerCase()}`}
          </Button>
        </>
      }
    >
      <form id="contact-editor-form" className="lm-form" onSubmit={submit}>
        <FormField label="Name" required>
          <TextField
            required
            value={name}
            onChange={(e) => setName(e.currentTarget.value)}
            placeholder={kind === "CUSTOMER" ? "Ada Supplies" : "Bob Foundry"}
            autoFocus
          />
        </FormField>
        <div className="lm-form-grid">
          <FormField label="Email">
            <TextField
              type="email"
              value={email ?? ""}
              onChange={(e) => setEmail(e.currentTarget.value)}
              placeholder="billing@example.com"
            />
          </FormField>
          <FormField label="Phone">
            <TextField
              value={phone ?? ""}
              onChange={(e) => setPhone(e.currentTarget.value)}
              placeholder="+1 555 0100"
            />
          </FormField>
        </div>
        <FormField label="Notes">
          <TextField
            value={notes}
            onChange={(e) => setNotes(e.currentTarget.value)}
            placeholder="Payment terms, context…"
          />
        </FormField>
        {error ? (
          <Surface tone="secondary" radius="md" style={{ padding: 10 }} role="alert">
            <Text variant="small" style={{ color: "var(--lm-danger-default)" }}>
              {error}
            </Text>
          </Surface>
        ) : null}
      </form>
    </Modal>
  );
}

/** Shared CRUD surface for the `contacts` domain — Customers and Vendors
 * differ only by kind filter. */
export function ContactsPage({
  tenant,
  kind,
  title,
  description,
  singular,
}: {
  tenant: string;
  kind: "CUSTOMER" | "VENDOR";
  title: string;
  description: string;
  singular: string;
}): React.JSX.Element {
  const [editor, setEditor] = useState<EditorState>({ open: false, contact: null });
  const [search, setSearch] = useState("");
  const queryClient = useQueryClient();
  const contactsQuery = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), kind],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.contacts({ kind, signal }),
  });
  const deactivate = useMutation({
    mutationFn: (contact: Contact) => accountingApi.deactivateContact(contact),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: workspaceKeys.contacts(tenant) }),
  });
  const contacts = (contactsQuery.data?.contacts ?? []).filter(
    (contact) =>
      !search.trim() ||
      `${contact.name} ${contact.email ?? ""} ${contact.phone ?? ""}`
        .toLowerCase()
        .includes(search.trim().toLowerCase()),
  );
  return (
    <div className="lm-page">
      <PageHeader
        title={title}
        subtitle={description}
        actions={
          <Button icon="plus" onClick={() => setEditor({ open: true, contact: null })}>
            New {singular.toLowerCase()}
          </Button>
        }
      />
      <DataCard
        title={title}
        subtitle={`${contacts.length} records`}
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: `Search ${title.toLowerCase()}…`,
        }}
        loading={contactsQuery.isLoading}
        error={contactsQuery.error ? { message: queryError(contactsQuery.error) } : null}
        onRetry={() => void contactsQuery.refetch()}
        empty={{
          title: `No ${title.toLowerCase()} yet`,
          body: `Create your first ${singular.toLowerCase()} to start building the book.`,
          action: (
            <Button variant="secondary" onClick={() => setEditor({ open: true, contact: null })}>
              New {singular.toLowerCase()}
            </Button>
          ),
        }}
      >
        {contacts.map((contact) => (
          <RecordRow
            key={contact.id}
            initials={contact.name.slice(0, 1).toUpperCase()}
            title={contact.name}
            subtitle={[contact.email, contact.phone].filter(Boolean).join(" · ") || "—"}
            status={{
              label: contact.is_active ? "Active" : "Inactive",
              tone: contact.is_active ? "success" : "neutral",
            }}
            trailingBottom={
              contact.is_active && contact.party_id != null ? (
                <button
                  type="button"
                  className="fu-link"
                  onClick={(e) => {
                    e.stopPropagation();
                    deactivate.mutate(contact);
                  }}
                >
                  Deactivate
                </button>
              ) : undefined
            }
            onClick={() => setEditor({ open: true, contact })}
          />
        ))}
      </DataCard>
      {editor.open ? (
        <ContactEditor
          state={editor}
          kind={kind}
          singular={singular}
          onClose={() => setEditor({ open: false, contact: null })}
        />
      ) : null}
    </div>
  );
}
