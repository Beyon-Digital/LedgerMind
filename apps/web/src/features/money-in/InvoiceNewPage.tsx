//! `screen.invoice-new` — collect the invoice spec (customer, due date,
//! lines, memo) and create the DRAFT via `commercial.document.draft`.
//! Decision layout: single column + sticky primary action. The draft then
//! goes to `invoice-review` for the read-back + issue step.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Button,
  DataCard,
  EmptyState,
  ErrorState,
  FormField,
  IconButton,
  Modal,
  PageHeader,
  Select,
  Surface,
  TextField,
} from "@finops/ui";

import { navigate } from "../../lib/router";
import { activeTenantId } from "../../lib/active-workspace";
import { usePrimaryBook } from "../../lib/finance";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import {
  createCustomerParty,
  documentResultId,
  draftInvoice,
  getDocumentHeader,
  getEntityProfile,
  listCommercialContacts,
  listDocumentLines,
  receiptError,
  receiptSucceeded,
  updateInvoiceDraft,
  type DocumentLine,
} from "./api";
import {
  todayIsoDate,
  validateCustomerInput,
  validateInvoiceInput,
  type InvoiceLineInput,
} from "./model";
import { DecisionBar, LaneLoading, LaneNotice } from "./shared";
import { priceFor, trimPrice } from "../items/itemModel";
import { ItemPicker, type ItemChoice } from "../suite/ItemPicker";
import { carriedLineFields } from "../suite/lineTax";
import { useTotalsPreview } from "./InvoiceTotalsPreview";

/** Inline "new customer" — `commercial.party.create` with the customer
 * role; the new party_id is selected in the picker on success. */
function NewCustomerModal({
  open,
  onClose,
  onCreated,
}: {
  open: boolean;
  onClose: () => void;
  onCreated: (partyId: string, name: string) => void;
}): React.JSX.Element {
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const tenant = activeTenantId() ?? "default";
  const create = useMutation({
    mutationFn: () =>
      createCustomerParty(tenant, { display_name: name.trim(), email: email.trim() || null }),
  });
  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    setError("");
    const invalid = validateCustomerInput({ name });
    if (invalid) {
      setError(invalid);
      return;
    }
    try {
      const result = await create.mutateAsync();
      if (!receiptSucceeded(result)) {
        setError(receiptError(result));
        return;
      }
      const partyId =
        (result.receipt?.result &&
        typeof result.receipt.result === "object" &&
        !Array.isArray(result.receipt.result) &&
        typeof result.receipt.result["party_id"] === "string"
          ? result.receipt.result["party_id"]
          : null) ?? "";
      await queryClient.invalidateQueries({ queryKey: workspaceKeys.moneyCustomers(tenant) });
      onCreated(partyId, name.trim());
      setName("");
      setEmail("");
      onClose();
    } catch (reason) {
      setError(queryError(reason));
    }
  };
  return (
    <Modal
      open={open}
      title="New customer"
      description="Adds a customer to this workspace — available immediately on invoices."
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form="lm-new-customer-form" loading={create.isPending}>
            Create customer
          </Button>
        </>
      }
    >
      <form id="lm-new-customer-form" className="lm-form" onSubmit={submit}>
        <FormField label="Name" required>
          <TextField
            required
            value={name}
            onChange={(e) => setName(e.currentTarget.value)}
            placeholder="Northstar Labs"
            autoFocus
          />
        </FormField>
        <FormField label="Billing email" hint="Optional — invoices aren't emailed yet.">
          <TextField
            type="email"
            value={email}
            onChange={(e) => setEmail(e.currentTarget.value)}
            placeholder="billing@customer.com"
          />
        </FormField>
        {error ? <LaneNotice>{error}</LaneNotice> : null}
      </form>
    </Modal>
  );
}

/** A line plus what the picker shows. `item` is for display only and never sent. */
type Line = InvoiceLineInput & {
  item?: ItemChoice | null;
  /** The stored line this one was loaded from, so saving the edit keeps what
   * the form does not show: its tax choice and reason, discount, account. */
  stored?: DocumentLine;
};

const blankLine = (): Line => ({ description: "", quantity: "1", unit_price: "" });

/** Picking an item fills what is still empty: the description and the unit price
 * in the invoice's currency. Anything the person already typed stays. */
function withItem(line: Line, choice: ItemChoice | null, currency: string): Line {
  if (!choice) return { ...line, item: null, catalog_item_id: null, uom_code: null };
  const price = priceFor(choice.item, currency);
  return {
    ...line,
    item: choice,
    catalog_item_id: choice.item.catalog_item_id,
    uom_code: choice.item.uom_code,
    description: line.description.trim() ? line.description : choice.item.label,
    unit_price: line.unit_price.trim() || !price ? line.unit_price : trimPrice(price),
  };
}

export function InvoiceNewPage({
  tenant,
  headerId,
}: {
  tenant: string;
  /** When set, this form edits the existing DRAFT instead of creating one
   * (`commercial.document.update` under the draft's row_version). */
  headerId?: string;
}): React.JSX.Element {
  const book = usePrimaryBook();
  const bookId = book.data ?? null;

  // Editing an existing draft — hydrate the form from the stored header/lines.
  const draftQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId ?? "new", tenant), "header"],
    staleTime: stale.feed,
    enabled: headerId != null,
    queryFn: ({ signal }) => getDocumentHeader(headerId ?? "", { signal }),
  });
  const draftLinesQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId ?? "new", tenant), "lines"],
    staleTime: stale.feed,
    enabled: headerId != null && draftQuery.data != null,
    queryFn: ({ signal }) => listDocumentLines(headerId ?? "", { signal }),
  });

  // How each stored line's tax was settled, read so an edit sends it back
  // unchanged (an override and its reason are not the form's to drop).
  const taxPreview = useTotalsPreview(
    tenant,
    headerId ?? "none",
    draftQuery.data?.row_version ?? 0,
    headerId != null && draftQuery.data != null,
  );

  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });
  const profileQuery = useQuery({
    queryKey: workspaceKeys.entityProfile(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });

  const [partyId, setPartyId] = useState("");
  const [currency, setCurrency] = useState<string | null>(null);
  const [dueDate, setDueDate] = useState("");
  const [memo, setMemo] = useState("");
  const [lines, setLines] = useState<Line[]>([blankLine()]);
  const [hydrated, setHydrated] = useState(false);
  const [error, setError] = useState("");
  const [customerModal, setCustomerModal] = useState(false);
  const queryClient = useQueryClient();

  const effectiveCurrency = currency ?? profileQuery.data?.functional_currency ?? "";
  const editing = headerId != null;

  // Hydrate once the stored draft arrives (one-shot — the draft is edited
  // spec state from that point).
  const draft = draftQuery.data;
  const storedLines = draftLinesQuery.data;
  if (editing && draft && storedLines && !hydrated) {
    setHydrated(true);
    setPartyId(draft.party_id ?? "");
    setCurrency(draft.currency);
    setDueDate(draft.due_date ?? "");
    setMemo(draft.memo);
    setLines(
      storedLines.length
        ? storedLines.map((l) => ({
            description: l.description,
            quantity: l.quantity,
            unit_price: l.unit_price,
            catalog_item_id: l.catalog_item_id,
            uom_code: l.uom_code,
            stored: l,
            item: l.catalog_item_id
              ? ({
                  id: l.catalog_item_id,
                  label: "Linked item",
                  item: undefined,
                } as unknown as ItemChoice)
              : null,
          }))
        : [blankLine()],
    );
  }

  const save = useMutation({
    mutationFn: () =>
      editing && draft
        ? updateInvoiceDraft(
            tenant,
            {
              header_id: draft.header_id,
              expected_version: draft.row_version,
              party_id: partyId,
              currency: effectiveCurrency,
              due_date: dueDate.trim() || null,
              memo: memo.trim(),
              lines: lines.map((l) => ({
                description: l.description.trim(),
                quantity: l.quantity.trim(),
                unit_price: l.unit_price.trim(),
                catalog_item_id: l.catalog_item_id ?? null,
                uom_code: l.uom_code ?? null,
                carried:
                  l.stored && taxPreview.data
                    ? carriedLineFields(l.stored, taxPreview.data)
                    : undefined,
              })),
            },
            draft.book_id,
          )
        : draftInvoice(tenant, bookId ?? "", {
            party_id: partyId,
            currency: effectiveCurrency,
            due_date: dueDate.trim() || null,
            memo: memo.trim(),
            source_channel: "WEB",
            lines: lines.map((l) => ({
              description: l.description.trim(),
              quantity: l.quantity.trim(),
              unit_price: l.unit_price.trim(),
              catalog_item_id: l.catalog_item_id ?? null,
              uom_code: l.uom_code ?? null,
            })),
          }),
    onSuccess: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  const submit = async () => {
    setError("");
    const invalid = validateInvoiceInput({
      party_id: partyId || null,
      currency: effectiveCurrency,
      due_date: dueDate,
      lines,
    });
    if (invalid) {
      setError(invalid);
      return;
    }
    if (!bookId) {
      setError("No primary book is active for this workspace yet.");
      return;
    }
    if (editing && lines.some((l) => l.stored) && !taxPreview.data) {
      // Saving without it would settle every line's tax afresh and lose any
      // choice a person made with a reason.
      if (taxPreview.isError) void taxPreview.refetch();
      setError(
        taxPreview.isError
          ? "The tax already set on these lines couldn’t be read, so nothing was saved. Try again."
          : "The tax already set on these lines is still loading. Try again in a moment.",
      );
      return;
    }
    try {
      const result = await save.mutateAsync();
      if (!receiptSucceeded(result)) {
        setError(receiptError(result));
        return;
      }
      const nextHeaderId = editing ? draft?.header_id : documentResultId(result);
      if (!nextHeaderId) {
        setError("Draft saved but its id didn't come back — refresh the invoice list.");
        return;
      }
      navigate(`/app/money/invoices/${nextHeaderId}/review`);
    } catch (reason) {
      setError(queryError(reason));
    }
  };

  const customers = (contactsQuery.data ?? []).filter((c) => c.party_id != null);
  const loading =
    contactsQuery.isLoading ||
    profileQuery.isLoading ||
    book.isLoading ||
    (editing && (draftQuery.isLoading || draftLinesQuery.isLoading));

  return (
    <div className="lm-page">
      <PageHeader
        title={editing ? "Edit draft invoice" : "New invoice"}
        subtitle="Draft first — nothing is issued or numbered until you review it."
      />

      {loading ? (
        <LaneLoading label="Loading customers…" />
      ) : contactsQuery.isError ? (
        <ErrorState
          title="Customers unavailable"
          body={queryError(contactsQuery.error)}
          onRetry={() => void contactsQuery.refetch()}
        />
      ) : customers.length === 0 ? (
        <EmptyState
          icon="customers"
          title="No customers yet"
          body="An invoice needs a customer — create the first one."
          action={
            <Button variant="secondary" icon="plus" onClick={() => setCustomerModal(true)}>
              New customer
            </Button>
          }
        />
      ) : (
        <>
          <DataCard title="Customer & terms">
            <div className="lm-form">
              <FormField label="Customer" required>
                <div style={{ display: "flex", gap: 10 }}>
                  <Select
                    value={partyId}
                    onChange={(e) => setPartyId(e.currentTarget.value)}
                    style={{ flex: 1 }}
                  >
                    <option value="">Choose a customer…</option>
                    {customers.map((c) => (
                      <option key={c.party_id} value={c.party_id ?? c.id}>
                        {c.name}
                      </option>
                    ))}
                  </Select>
                  <Button variant="secondary" onClick={() => setCustomerModal(true)}>
                    New
                  </Button>
                </div>
              </FormField>
              <div className="lm-form-grid">
                <FormField label="Currency" required>
                  <TextField
                    value={effectiveCurrency}
                    onChange={(e) => setCurrency(e.currentTarget.value.toUpperCase())}
                    placeholder={profileQuery.data?.functional_currency ?? "INR"}
                    maxLength={8}
                  />
                </FormField>
                <FormField label="Due date" hint="YYYY-MM-DD — optional">
                  <TextField
                    value={dueDate}
                    onChange={(e) => setDueDate(e.currentTarget.value)}
                    placeholder={todayIsoDate()}
                  />
                </FormField>
              </div>
              <FormField label="Memo" hint="Shown on the invoice — optional">
                <TextField
                  value={memo}
                  onChange={(e) => setMemo(e.currentTarget.value)}
                  placeholder="March services, PO 4471…"
                />
              </FormField>
            </div>
          </DataCard>

          <DataCard
            title="Lines"
            subtitle="Description, quantity and unit price — tax and totals are calculated on issue."
          >
            <div className="lm-form">
              {lines.map((line, index) => (
                <Surface key={index} tone="secondary" radius="md" style={{ padding: 12 }}>
                  <div className="lm-form">
                    <ItemPicker
                      value={line.item ?? null}
                      onChange={(choice) =>
                        setLines((prev) =>
                          prev.map((l, i) =>
                            i === index ? withItem(l, choice, effectiveCurrency) : l,
                          ),
                        )
                      }
                    />
                    <FormField label={`Line ${index + 1}`} required>
                      <TextField
                        value={line.description}
                        onChange={(e) => {
                          const value = e.currentTarget.value;
                          setLines((prev) =>
                            prev.map((l, i) => (i === index ? { ...l, description: value } : l)),
                          );
                        }}
                        placeholder="Design sprint, March"
                      />
                    </FormField>
                    <div className="lm-form-grid" style={{ gridTemplateColumns: "1fr 1fr auto" }}>
                      <FormField label="Qty" required>
                        <TextField
                          value={line.quantity}
                          onChange={(e) => {
                            const value = e.currentTarget.value;
                            setLines((prev) =>
                              prev.map((l, i) => (i === index ? { ...l, quantity: value } : l)),
                            );
                          }}
                          inputMode="decimal"
                          placeholder="1"
                        />
                      </FormField>
                      <FormField label={`Unit price (${effectiveCurrency || "—"})`} required>
                        <TextField
                          value={line.unit_price}
                          onChange={(e) => {
                            const value = e.currentTarget.value;
                            setLines((prev) =>
                              prev.map((l, i) => (i === index ? { ...l, unit_price: value } : l)),
                            );
                          }}
                          inputMode="decimal"
                          placeholder="0.0000"
                        />
                      </FormField>
                      <div style={{ alignSelf: "end" }}>
                        <IconButton
                          icon="close"
                          aria-label={`Remove line ${index + 1}`}
                          variant="ghost"
                          onClick={() => setLines((prev) => prev.filter((_, i) => i !== index))}
                          disabled={lines.length <= 1}
                        />
                      </div>
                    </div>
                  </div>
                </Surface>
              ))}
              <Button
                variant="ghost"
                icon="plus"
                onClick={() => setLines((prev) => [...prev, blankLine()])}
                style={{ alignSelf: "flex-start" }}
              >
                Add line
              </Button>
            </div>
          </DataCard>

          {error ? <LaneNotice>{error}</LaneNotice> : null}

          <DecisionBar note="Saves a draft — the customer can't see it and nothing posts until you review and issue.">
            <Button
              variant="ghost"
              onClick={() =>
                navigate(
                  editing && draft
                    ? `/app/money/invoices/${draft.header_id}/review`
                    : "/app/money/incoming",
                )
              }
            >
              Cancel
            </Button>
            <Button icon="check" onClick={() => void submit()} loading={save.isPending}>
              {editing ? "Save & review" : "Review invoice"}
            </Button>
          </DecisionBar>
        </>
      )}

      <NewCustomerModal
        open={customerModal}
        onClose={() => setCustomerModal(false)}
        onCreated={(party) => setPartyId(party)}
      />
    </div>
  );
}
