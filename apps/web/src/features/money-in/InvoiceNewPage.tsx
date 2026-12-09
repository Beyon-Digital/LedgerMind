//! `screen.invoice-new` — collect the invoice spec (customer, due date,
//! lines, memo) and create the DRAFT via `commercial.document.draft`. From here
//! it can be saved, previewed on `invoice-review`, or saved and issued in one
//! step after a one-line confirmation. Quotes use the same form.
//!
//! Retries never duplicate: the form keeps the draft it made, and each command
//! keeps its key until the server records a refusal.

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Button,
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
import {
  Button as ActionButton,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  InlineError,
  toast,
} from "@finops/ui/primitives";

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
  issueInvoice,
} from "./api";
import { documentPath, documentWords } from "./kinds";
import {
  todayIsoDate,
  validateCustomerInput,
  validateInvoiceInput,
  type InvoiceLineInput,
} from "./model";
import { DecisionBar, LaneLoading, LaneNotice, SectionCard } from "./shared";
import { priceFor, trimPrice } from "../items/itemModel";
import { ItemPicker, type ItemChoice } from "../suite/ItemPicker";
import { carriedLineFields, describeTaxRefusal } from "../suite/lineTax";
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
        <FormField label="Billing email">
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
  kind = "INVOICE",
}: {
  tenant: string;
  /** What a new document is; an edited draft keeps its own kind. */
  kind?: "INVOICE" | "QUOTE";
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
  /** A save found a problem in the details that start folded: open them and keep them open. */
  const [detailsOpen, setDetailsOpen] = useState(false);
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

  const docKind = editing ? (draft?.kind ?? kind) : kind;
  const words = documentWords(docKind);
  /** The draft this form has saved, and what was in the form when it did. */
  const saved = useRef<{ headerId: string; signature: string } | null>(null);
  const [formKey] = useState(() => globalThis.crypto.randomUUID());
  const refusals = useRef(0);
  const [busy, setBusy] = useState<"" | "preview" | "draft" | "issue">("");
  const [confirming, setConfirming] = useState(false);
  /** The draft that was saved but could not be issued. */
  const [unissued, setUnissued] = useState<{ headerId: string; message: string } | null>(null);

  const content = {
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
        l.stored && taxPreview.data ? carriedLineFields(l.stored, taxPreview.data) : undefined,
    })),
  };

  const save = useMutation({
    mutationFn: (
      target: { header_id: string; expected_version: number; book_id: string | null } | null,
    ) =>
      target
        ? updateInvoiceDraft(
            tenant,
            {
              ...content,
              header_id: target.header_id,
              expected_version: target.expected_version,
            },
            target.book_id,
          )
        : draftInvoice(
            tenant,
            bookId ?? "",
            {
              ...content,
              kind: kind === "QUOTE" ? "QUOTE" : "INVOICE",
              source_channel: "WEB",
              lines: content.lines.map((line) => ({ ...line, carried: undefined })),
            },
            {},
            `${formKey}.${refusals.current}`,
          ),
    onSuccess: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  /** What stops a save, in words; null when the form can be sent. */
  const problem = (): boolean => {
    setError("");
    setUnissued(null);
    const invalid = validateInvoiceInput({
      party_id: partyId || null,
      currency: effectiveCurrency,
      due_date: dueDate,
      lines,
    });
    if (invalid) {
      if (partyId && (!effectiveCurrency.trim() || /^Due date/.test(invalid))) setDetailsOpen(true);
      setError(invalid);
      return true;
    }
    if (!bookId) {
      setError("No primary book is active for this workspace yet.");
      return true;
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
      return true;
    }
    return false;
  };

  /** Saves what the form holds, once; the id of its draft, or null. */
  const saveDraft = async (): Promise<string | null> => {
    const signature = JSON.stringify(content);
    if (saved.current?.signature === signature) return saved.current.headerId;
    let target = null;
    if (saved.current) {
      const header = await getDocumentHeader(saved.current.headerId);
      if (header && header.status !== "DRAFT") return saved.current.headerId;
      target = {
        header_id: saved.current.headerId,
        expected_version: header?.row_version ?? 0,
        book_id: header?.book_id ?? bookId,
      };
    } else if (editing && draft) {
      target = {
        header_id: draft.header_id,
        expected_version: draft.row_version,
        book_id: draft.book_id,
      };
    }
    const result = await save.mutateAsync(target);
    if (!receiptSucceeded(result)) {
      refusals.current += 1;
      setError(receiptError(result));
      return null;
    }
    const id = target?.header_id ?? documentResultId(result);
    if (!id) {
      setError(`Draft saved but its id didn't come back — refresh the ${words.noun} list.`);
      return null;
    }
    saved.current = { headerId: id, signature };
    return id;
  };

  const submit = async (then: "preview" | "draft") => {
    if (problem()) return;
    setBusy(then);
    try {
      const id = await saveDraft();
      if (!id) return;
      if (then === "preview") {
        navigate(documentPath(docKind, id, "review"));
      } else {
        toast.success("Draft saved");
        navigate(words.list);
      }
    } catch (reason) {
      setError(queryError(reason));
    } finally {
      setBusy("");
    }
  };

  const issueNow = async () => {
    setConfirming(false);
    setBusy("issue");
    let id: string | null = null;
    const refuse = (message: string) => {
      const refusal = describeTaxRefusal(message, { action: "issue" });
      if (id) setUnissued({ headerId: id, message: refusal?.sentence ?? message });
      else setError(message);
    };
    try {
      id = await saveDraft();
      if (!id) return;
      const header = await getDocumentHeader(id);
      if (!header) {
        refuse("The saved draft couldn’t be read back.");
        return;
      }
      if (header.status === "DRAFT") {
        const result = await issueInvoice(
          tenant,
          {
            header_id: id,
            expected_version: header.row_version,
            book_id: header.book_id ?? bookId ?? "",
            accounting_date: todayIsoDate(),
            issue_date: todayIsoDate(),
          },
          {},
          refusals.current,
        );
        if (!receiptSucceeded(result)) {
          refusals.current += 1;
          refuse(receiptError(result));
          return;
        }
        await invalidateMoneyInWrites(queryClient, tenant);
      }
      navigate(documentPath(docKind, id, "issued"));
    } catch (reason) {
      refuse(queryError(reason));
    } finally {
      setBusy("");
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
      <PageHeader title={editing ? `Edit draft ${words.noun}` : `New ${words.noun}`} />

      {loading ? (
        <LaneLoading />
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
          action={
            <Button variant="secondary" icon="plus" onClick={() => setCustomerModal(true)}>
              New customer
            </Button>
          }
        />
      ) : (
        <>
          <div className="lm-form">
            <FormField label="Customer" required>
              <div style={{ display: "flex", gap: 10 }}>
                <Select
                  aria-label="Customer"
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
                <Button variant="ghost" icon="plus" onClick={() => setCustomerModal(true)}>
                  New
                </Button>
              </div>
            </FormField>
          </div>

          <SectionCard icon="tasks" title="Lines">
            <div className="lm-form">
              {lines.map((line, index) => (
                <Surface key={index} tone="secondary" radius="md" style={{ padding: 12 }}>
                  <div className="lm-form">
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
          </SectionCard>

          <Disclosure
            key={detailsOpen ? "open" : "folded"}
            summary="More details"
            defaultOpen={detailsOpen}
          >
            <div className="lm-form-grid">
              <FormField label="Currency" required>
                <TextField
                  value={effectiveCurrency}
                  onChange={(e) => setCurrency(e.currentTarget.value.toUpperCase())}
                  placeholder={profileQuery.data?.functional_currency ?? "INR"}
                  maxLength={8}
                />
              </FormField>
              <FormField label="Due date">
                <TextField
                  value={dueDate}
                  onChange={(e) => setDueDate(e.currentTarget.value)}
                  placeholder={todayIsoDate()}
                />
              </FormField>
            </div>
            <FormField label="Memo">
              <TextField
                value={memo}
                onChange={(e) => setMemo(e.currentTarget.value)}
                placeholder="March services, PO 4471…"
              />
            </FormField>
            {lines.map((line, index) => (
              <ItemPicker
                key={index}
                label={lines.length > 1 ? `Item for line ${index + 1}` : "Item"}
                value={line.item ?? null}
                onChange={(choice) =>
                  setLines((prev) =>
                    prev.map((l, i) => (i === index ? withItem(l, choice, effectiveCurrency) : l)),
                  )
                }
              />
            ))}
          </Disclosure>

          {error ? <LaneNotice>{error}</LaneNotice> : null}
          {unissued ? (
            <InlineError
              message={`Saved as a draft, not issued. ${unissued.message}`}
              action={
                <ActionButton
                  size="compact"
                  onClick={() => navigate(documentPath(docKind, unissued.headerId, "review"))}
                >
                  Open the draft
                </ActionButton>
              }
            />
          ) : null}

          <DecisionBar>
            <Button
              variant="ghost"
              disabled={busy !== ""}
              onClick={() =>
                navigate(
                  editing && draft ? documentPath(docKind, draft.header_id, "review") : words.list,
                )
              }
            >
              Cancel
            </Button>
            <Button
              variant="ghost"
              onClick={() => void submit("preview")}
              loading={busy === "preview"}
              disabled={busy !== "" && busy !== "preview"}
            >
              Preview
            </Button>
            <Button
              variant="secondary"
              onClick={() => void submit("draft")}
              loading={busy === "draft"}
              disabled={busy !== "" && busy !== "draft"}
            >
              Save draft
            </Button>
            <Button
              icon="check"
              onClick={() => {
                if (!problem()) setConfirming(true);
              }}
              loading={busy === "issue"}
              disabled={busy !== "" && busy !== "issue"}
            >
              Save and issue
            </Button>
          </DecisionBar>

          <Dialog open={confirming} onOpenChange={setConfirming}>
            <DialogContent
              title={`Issue this ${words.noun}?`}
              description={
                docKind === "QUOTE"
                  ? "It gets a quote number and can no longer be edited."
                  : "It gets an invoice number, posts to your books and can no longer be edited."
              }
              size="sm"
              footer={
                <>
                  <DialogClose asChild>
                    <ActionButton>Cancel</ActionButton>
                  </DialogClose>
                  <ActionButton variant="primary" onClick={() => void issueNow()}>
                    Issue {words.noun}
                  </ActionButton>
                </>
              }
            />
          </Dialog>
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
