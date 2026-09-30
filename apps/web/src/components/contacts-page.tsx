import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { activeTenantId } from "../lib/active-workspace";
import { stale, workspaceKeys } from "../lib/query";
import { accountingApi, type Contact } from "../lib/accounting-api";
import { Badge, Button, ResponsiveModal } from "./primitives";

function queryError(error: unknown): string {
  return error instanceof Error ? error.message : "Could not load live data.";
}

interface EditorState {
  contact: Contact | null;
  open: boolean;
}

function ContactEditor({
  state,
  kind,
  singular,
  onClose,
  onSaved,
}: {
  state: EditorState;
  kind: "CUSTOMER" | "VENDOR";
  singular: string;
  onClose: () => void;
  onSaved: () => void;
}): React.JSX.Element | null {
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
        ? accountingApi.updateContact(editing.id, { name, email, phone, notes })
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
      onSaved();
      onClose();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : `${singular} could not be saved.`);
    }
  };
  return (
    <ResponsiveModal
      open={state.open}
      title={editing ? `Edit ${singular.toLowerCase()}` : `New ${singular.toLowerCase()}`}
      description={
        editing
          ? `Updates ${editing.name}'s ${singular.toLowerCase()} record.`
          : `Adds a ${singular.toLowerCase()} record to this workspace.`
      }
      onClose={onClose}
    >
      <form className="modal-form" onSubmit={submit}>
        <div className="form-grid">
          <label className="form-field">
            <span>Name</span>
            <input
              required
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder={kind === "CUSTOMER" ? "Ada Supplies" : "Bob Foundry"}
              autoFocus
            />
          </label>
          <label className="form-field">
            <span>Email</span>
            <input
              type="email"
              value={email ?? ""}
              onChange={(event) => setEmail(event.target.value)}
              placeholder="billing@example.com"
            />
          </label>
          <label className="form-field">
            <span>Phone</span>
            <input
              value={phone ?? ""}
              onChange={(event) => setPhone(event.target.value)}
              placeholder="+1 555 0100"
            />
          </label>
          <label className="form-field">
            <span>Notes</span>
            <input
              value={notes}
              onChange={(event) => setNotes(event.target.value)}
              placeholder="Payment terms, context…"
            />
          </label>
        </div>
        {error && (
          <div className="notice" role="alert">
            {error}
          </div>
        )}
        <div className="modal-actions">
          <Button variant="quiet" type="button" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={save.isPending}>
            {save.isPending
              ? "Saving…"
              : editing
                ? "Save changes"
                : `Create ${singular.toLowerCase()}`}
          </Button>
        </div>
      </form>
    </ResponsiveModal>
  );
}

function ContactRow({
  contact,
  onEdit,
  onDeactivate,
}: {
  contact: Contact;
  onEdit: () => void;
  onDeactivate: () => void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  return (
    <div className="data-row" key={contact.id}>
      <button className="entity-cell row-link" onClick={onEdit}>
        <span className="entity-avatar">{contact.name.slice(0, 1).toUpperCase()}</span>
        <strong>{contact.name}</strong>
      </button>
      <span>{contact.email || "—"}</span>
      <span>{contact.phone || "—"}</span>
      <Badge tone={contact.is_active ? "positive" : "neutral"}>
        {contact.is_active ? "Active" : "Inactive"}
      </Badge>
      <div className="row-actions">
        <button
          className="row-menu"
          aria-label={`Actions for ${contact.name}`}
          onClick={() => setOpen((value) => !value)}
        >
          ···
        </button>
        {open && (
          <div className="row-menu-popover">
            <button onClick={onEdit}>Edit</button>
            {contact.is_active && <button onClick={onDeactivate}>Deactivate</button>}
          </div>
        )}
      </div>
    </div>
  );
}

/** Shared CRUD surface for the `contacts` domain — the Customers and
 * Vendors nav items differ only by kind filter. */
export function ContactsPage({
  tenant,
  kind,
  eyebrow,
  title,
  description,
  singular,
}: {
  tenant: string;
  kind: "CUSTOMER" | "VENDOR";
  eyebrow: string;
  title: string;
  description: string;
  singular: string;
}): React.JSX.Element {
  const [editor, setEditor] = useState<EditorState>({ open: false, contact: null });
  const queryClient = useQueryClient();
  const contactsQuery = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), kind],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.contacts({ kind, signal }),
  });
  const deactivate = useMutation({
    mutationFn: (id: string) => accountingApi.deactivateContact(id),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: workspaceKeys.contacts(tenant) }),
  });
  const contacts = contactsQuery.data?.contacts ?? [];
  return (
    <div className="page">
      <div className="page-heading">
        <div>
          <span className="eyebrow">{eyebrow}</span>
          <h1>{title}</h1>
          <p>{description}</p>
        </div>
        <div className="heading-actions">
          <Button onClick={() => setEditor({ open: true, contact: null })}>
            New {singular.toLowerCase()}
          </Button>
        </div>
      </div>
      <section className="panel">
        <div className="panel-heading">
          <div>
            <span className="eyebrow">{eyebrow}</span>
            <h2>{title}</h2>
          </div>
          <Badge tone="neutral">{contacts.length} records</Badge>
        </div>
        {contactsQuery.isLoading ? (
          <div className="empty-state compact">
            <span>Loading live data…</span>
          </div>
        ) : contactsQuery.error ? (
          <div className="empty-state compact">
            <strong>{title} could not be loaded</strong>
            <span>{queryError(contactsQuery.error)}</span>
          </div>
        ) : contacts.length === 0 ? (
          <div className="empty-state">
            <strong>No {title.toLowerCase()} yet</strong>
            <span>Create your first {singular.toLowerCase()} to start building the book.</span>
          </div>
        ) : (
          <div className="data-table">
            <div className="data-row data-header">
              <span>Name</span>
              <span>Email</span>
              <span>Phone</span>
              <span>Status</span>
              <span />
            </div>
            {contacts.map((contact) => (
              <ContactRow
                key={contact.id}
                contact={contact}
                onEdit={() => setEditor({ open: true, contact })}
                onDeactivate={() => deactivate.mutate(contact.id)}
              />
            ))}
          </div>
        )}
      </section>
      {editor.open && (
        <ContactEditor
          state={editor}
          kind={kind}
          singular={singular}
          onClose={() => setEditor({ open: false, contact: null })}
          onSaved={() => setEditor({ open: false, contact: null })}
        />
      )}
    </div>
  );
}
