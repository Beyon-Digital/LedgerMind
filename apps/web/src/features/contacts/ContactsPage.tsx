import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ListChecks, Plus, Upload, X } from "@finops/ui/icons";

import {
  Button,
  DataCard,
  EmptyState,
  FormField,
  Modal,
  PageHeader,
  RecordRow,
  Surface,
  Text,
  TextField,
} from "@finops/ui";
import { Disclosure } from "@finops/ui/primitives";
import { HeaderAction } from "../../app/HeaderAction";
import { useAttempt } from "../../lib/attempt";
import { activeTenantId } from "../../lib/active-workspace";
import { stale, workspaceKeys } from "../../lib/query";
import { accountingApi, type Contact } from "../../lib/accounting-api";
import { navigate } from "../../lib/router";
import { findPartyDuplicates } from "../suite/api";
import { DuplicateList, recordHref } from "./PartyDuplicates";
import { useNewParam } from "../../lib/new-param";
import { PartyBulkDialog } from "./PartyBulkDialog";
import { PartyImportDialog } from "./PartyImportDialog";
import { queryError } from "../../lib/ui-hooks";
import { partyInitials } from "./partyModel";

/** Creates the party with the basics, then opens its record so the rest
 * (addresses, tax numbers, terms, bank details) is added where it is shown. */
function ContactEditor({
  open,
  kind,
  singular,
  onClose,
}: {
  open: boolean;
  kind: "CUSTOMER" | "VENDOR";
  singular: string;
  onClose: () => void;
}): React.JSX.Element {
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [phone, setPhone] = useState("");
  const [notes, setNotes] = useState("");
  const [error, setError] = useState("");
  // Look for similar records once typing pauses; a match is a heads-up, never a block.
  const [probe, setProbe] = useState({ name: "", email: "" });
  useEffect(() => {
    const timer = setTimeout(() => setProbe({ name: name.trim(), email: email.trim() }), 300);
    return () => clearTimeout(timer);
  }, [name, email]);
  const similar = useQuery({
    queryKey: [...workspaceKeys.contacts(activeTenantId() ?? "default"), "similar", probe],
    enabled: probe.name.length >= 2 || probe.email.includes("@"),
    queryFn: ({ signal }) =>
      findPartyDuplicates(
        { name: probe.name || undefined, email: probe.email || undefined },
        { signal },
      ),
  });
  const queryClient = useQueryClient();
  const attempt = useAttempt("commercial.party.create");
  const save = useMutation({
    mutationFn: () => {
      const spec = { kind, name, email, phone, notes };
      return attempt.run<{ party_id?: string } | null>(spec, (key) =>
        accountingApi.createContact(spec, key),
      );
    },
    onSuccess: () =>
      queryClient.invalidateQueries({
        queryKey: workspaceKeys.contacts(activeTenantId() ?? "default"),
      }),
  });
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setError("");
    try {
      const result = await save.mutateAsync();
      const created = result?.party_id;
      onClose();
      if (created) navigate(recordHref(kind, created));
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : `${singular} could not be saved.`);
    }
  };
  return (
    <Modal
      open={open}
      title={`New ${singular.toLowerCase()}`}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form="contact-editor-form" loading={save.isPending}>
            {`Create ${singular.toLowerCase()}`}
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
        <FormField label="Email">
          <TextField
            type="email"
            value={email ?? ""}
            onChange={(e) => setEmail(e.currentTarget.value)}
            placeholder="billing@example.com"
          />
        </FormField>
        <Disclosure summary="More details">
          <FormField label="Phone">
            <TextField
              value={phone ?? ""}
              onChange={(e) => setPhone(e.currentTarget.value)}
              placeholder="+1 555 0100"
            />
          </FormField>
          <FormField label="Notes">
            <TextField
              value={notes}
              onChange={(e) => setNotes(e.currentTarget.value)}
              placeholder="Payment terms, context…"
            />
          </FormField>
        </Disclosure>
        {similar.data && similar.data.length > 0 ? (
          <div role="status" className="flex flex-col gap-2">
            <Text variant="small">Similar records already exist.</Text>
            <DuplicateList items={similar.data} kind={kind} />
          </div>
        ) : null}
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
  singular,
}: {
  tenant: string;
  kind: "CUSTOMER" | "VENDOR";
  title: string;
  /** Still passed by the router; not shown. */
  description?: string;
  singular: string;
}): React.JSX.Element {
  const [creating, setCreating] = useState(false);
  useNewParam(() => setCreating(true));
  const [importing, setImporting] = useState(false);
  const [selecting, setSelecting] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [bulk, setBulk] = useState(false);
  const [search, setSearch] = useState("");
  const queryClient = useQueryClient();
  const contactsQuery = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), kind],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.contacts({ kind, signal }),
  });
  const status = useAttempt("commercial.party.update");
  const deactivate = useMutation({
    mutationFn: (contact: Contact) =>
      status.run([contact.party_id, contact.row_version, false], (key) =>
        accountingApi.deactivateContact(contact, key),
      ),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: workspaceKeys.contacts(tenant) }),
  });
  const reactivate = useMutation({
    mutationFn: (contact: Contact) =>
      status.run([contact.party_id, contact.row_version, true], (key) =>
        accountingApi.updateContact(contact, { is_active: true }, key),
      ),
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
        actions={
          <>
            <HeaderAction
              icon={selecting ? X : ListChecks}
              label={selecting ? "Stop selecting" : "Select"}
              onClick={() => {
                setSelecting((on) => !on);
                setSelected(new Set());
              }}
            />
            <HeaderAction icon={Upload} label="Import CSV" onClick={() => setImporting(true)} />
            <HeaderAction
              icon={Plus}
              label={`New ${singular.toLowerCase()}`}
              primary
              onClick={() => setCreating(true)}
            />
          </>
        }
      />
      {selecting ? (
        <div
          role="status"
          style={{ display: "flex", gap: 12, alignItems: "center", padding: "8px" }}
        >
          <Text variant="small">{selected.size} selected</Text>
          <Button
            variant="ghost"
            onClick={() =>
              setSelected(
                new Set(
                  contacts.filter((c) => c.party_id != null).map((c) => c.party_id as string),
                ),
              )
            }
          >
            Select all shown
          </Button>
          <Button variant="secondary" disabled={selected.size === 0} onClick={() => setBulk(true)}>
            Edit selected
          </Button>
        </div>
      ) : null}
      <DataCard
        icon="users"
        title={title}
        subtitle={contacts.length > 0 ? `${contacts.length} records` : undefined}
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: `Search ${title.toLowerCase()}…`,
        }}
        loading={contactsQuery.isLoading}
        error={contactsQuery.error ? { message: queryError(contactsQuery.error) } : null}
        onRetry={() => void contactsQuery.refetch()}
      >
        {contacts.length === 0 ? (
          <EmptyState
            icon={kind === "CUSTOMER" ? "customers" : "vendors"}
            title={`No ${title.toLowerCase()} yet`}
          />
        ) : null}
        {contacts.map((contact) => (
          <RecordRow
            key={contact.id}
            initials={partyInitials(contact.name)}
            title={contact.name}
            subtitle={[contact.email, contact.phone].filter(Boolean).join(" · ") || "—"}
            status={contact.is_active ? undefined : { label: "Inactive", tone: "neutral" }}
            trailingTop={
              selecting && contact.party_id != null ? (
                <input
                  type="checkbox"
                  aria-label={`Select ${contact.name}`}
                  checked={selected.has(contact.party_id)}
                  onClick={(e) => e.stopPropagation()}
                  onChange={(e) =>
                    setSelected((prev) => {
                      const next = new Set(prev);
                      if (e.target.checked) next.add(contact.party_id as string);
                      else next.delete(contact.party_id as string);
                      return next;
                    })
                  }
                />
              ) : undefined
            }
            trailingBottom={
              contact.party_id != null ? (
                <button
                  type="button"
                  className="fu-link"
                  onClick={(e) => {
                    e.stopPropagation();
                    if (contact.is_active) deactivate.mutate(contact);
                    else reactivate.mutate(contact);
                  }}
                >
                  {contact.is_active ? "Deactivate" : "Reactivate"}
                </button>
              ) : undefined
            }
            onClick={
              contact.party_id != null
                ? () => navigate(recordHref(kind, contact.party_id as string))
                : undefined
            }
          />
        ))}
      </DataCard>
      {importing ? (
        <PartyImportDialog kind={kind} open onOpenChange={(o) => !o && setImporting(false)} />
      ) : null}
      {bulk ? (
        <PartyBulkDialog
          open
          parties={contacts
            .filter((c) => c.party_id != null && selected.has(c.party_id))
            .map((c) => ({ party_id: c.party_id as string, row_version: c.row_version as number }))}
          onOpenChange={(o) => {
            if (!o) {
              setBulk(false);
              setSelected(new Set());
              setSelecting(false);
            }
          }}
        />
      ) : null}
      {creating ? (
        <ContactEditor open kind={kind} singular={singular} onClose={() => setCreating(false)} />
      ) : null}
    </div>
  );
}
