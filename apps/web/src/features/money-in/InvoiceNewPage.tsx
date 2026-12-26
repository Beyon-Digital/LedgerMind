//! `screen.invoice-new` — collect the invoice spec (customer, due date,
//! lines, memo) and create the DRAFT via `commercial.document.draft`. From here
//! it can be saved, previewed on `invoice-review`, or saved and issued in one
//! step after a one-line confirmation. Quotes use the same form.
//!
//! Retries never duplicate: the form keeps the draft it made, and each command
//! keeps its key until the server records a refusal.

import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { Plus, X } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import {
  Button,
  DatePicker,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  EmptyState,
  EntityPicker,
  Field,
  InlineError,
  Input,
  SectionTitle,
  toast,
  type PickerItem,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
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
import { hasInvoiceErrors, invoiceErrors, todayIsoDate, type InvoiceLineInput } from "./model";
import { DecisionBar, LaneLoading, LoadFailed, partyName } from "./shared";
import { priceFor, trimPrice } from "../items/itemModel";
import { ItemPicker, type ItemChoice } from "../suite/ItemPicker";
import { carriedLineFields, describeTaxRefusal } from "../suite/lineTax";
import { useTotalsPreview } from "./InvoiceTotalsPreview";

/** A new customer without leaving the form (`commercial.party.create`); the
 * form then has them chosen. */
function NewCustomerDialog({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: (partyId: string) => void;
}): React.JSX.Element {
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const queryClient = useQueryClient();
  const tenant = activeTenantId() ?? "default";
  const attempt = useAttempt("commercial.party.create");
  const create = useMutation({
    mutationFn: async () => {
      const details = { display_name: name.trim(), email: email.trim() || null };
      const result = await attempt.hold(details, (key) => createCustomerParty(details, key));
      if (!receiptSucceeded(result)) throw new Error(receiptError(result));
      const created = result.receipt?.result;
      const partyId =
        created && typeof created === "object" && !Array.isArray(created)
          ? created["party_id"]
          : null;
      await queryClient.invalidateQueries({ queryKey: workspaceKeys.moneyCustomers(tenant) });
      return typeof partyId === "string" ? partyId : "";
    },
    onSuccess: (partyId) => {
      onCreated(partyId);
      onClose();
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !create.isPending && onClose()}>
      <DialogContent
        title="New customer"
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={create.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              type="submit"
              form="new-customer-form"
              variant="primary"
              pending={create.isPending}
            >
              Create customer
            </Button>
          </>
        }
      >
        <form
          id="new-customer-form"
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            setSubmitted(true);
            if (name.trim() && !create.isPending) create.mutate();
          }}
        >
          <Field
            label="Name"
            required
            error={submitted && !name.trim() ? "Enter the customer’s name." : null}
          >
            {(control) => (
              <Input
                {...control}
                value={name}
                autoComplete="off"
                onChange={(event) => setName(event.target.value)}
              />
            )}
          </Field>
          <Field label="Billing email">
            {(control) => (
              <Input
                {...control}
                type="email"
                value={email}
                autoComplete="off"
                onChange={(event) => setEmail(event.target.value)}
              />
            )}
          </Field>
          {create.isError ? <InlineError message={queryError(create.error)} /> : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** A line plus what the picker shows. `item` is for display only and never sent. */
type Line = InvoiceLineInput & {
  /** This form's own name for the row, so removing one keeps the others' state. */
  rowId: number;
  item?: ItemChoice | null;
  /** The stored line this one was loaded from, so saving the edit keeps what
   * the form does not show: its tax choice and reason, discount, account. */
  stored?: DocumentLine;
};

const blankLine = (rowId: number): Line => ({
  rowId,
  description: "",
  quantity: "1",
  unit_price: "",
});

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
  const rowIds = useRef(0);
  const newLine = () => blankLine(rowIds.current++);
  const [lines, setLines] = useState<Line[]>(() => [newLine()]);
  const [hydrated, setHydrated] = useState(false);
  const [error, setError] = useState("");
  const [submitted, setSubmitted] = useState(false);
  /** What was typed as the due date is not a date. */
  const [dueDateRefused, setDueDateRefused] = useState(false);
  /** A save found a problem in the details that start folded: open them and keep them open. */
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [addingCustomer, setAddingCustomer] = useState(false);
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
            rowId: rowIds.current++,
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
        : [newLine()],
    );
  }

  const docKind = editing ? (draft?.kind ?? kind) : kind;
  const words = documentWords(docKind);
  /** The draft this form has saved, and what was in the form when it did. */
  const saved = useRef<{ headerId: string; signature: string } | null>(null);
  // Each its own key for this opening of the form: a retry records once, and the
  // same details entered again later are another document.
  const drafts = useAttempt("commercial.document.draft");
  const updates = useAttempt("commercial.document.update");
  const issues = useAttempt("commercial.document.issue");
  const [busy, setBusy] = useState<"" | "preview" | "draft" | "issue">("");
  const [confirming, setConfirming] = useState(false);
  /** The draft that was saved but could not be issued. */
  const [unissued, setUnissued] = useState<{ headerId: string; message: string } | null>(null);
  // The buttons stay on screen while a long form scrolls; what went wrong must too.
  const refusalRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (error || unissued) refusalRef.current?.scrollIntoView?.({ block: "center" });
  }, [error, unissued]);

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
    ) => {
      if (target) {
        const { book_id, ...stored } = target;
        const input = { ...content, ...stored };
        return updates.hold(input, (key) => updateInvoiceDraft(input, book_id, key));
      }
      const input = {
        ...content,
        kind: kind === "QUOTE" ? ("QUOTE" as const) : ("INVOICE" as const),
        source_channel: "WEB",
        lines: content.lines.map((line) => ({ ...line, carried: undefined })),
      };
      return drafts.hold(input, (key) => draftInvoice(bookId ?? "", input, key));
    },
    onSuccess: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  const errors = invoiceErrors({
    party_id: partyId || null,
    currency: effectiveCurrency,
    lines,
  });
  const shown = submitted ? errors : null;
  const updateLine = (rowId: number, patch: Partial<Line>) =>
    setLines((prev) => prev.map((l) => (l.rowId === rowId ? { ...l, ...patch } : l)));

  /** Whether something stops a save. It is said by the field it is about. */
  const problem = (): boolean => {
    setError("");
    setUnissued(null);
    setSubmitted(true);
    if (dueDateRefused || hasInvoiceErrors(errors)) {
      if (errors.currency || dueDateRefused) setDetailsOpen(true);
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
      // Only the tax is missing, and the review page is where it is chosen.
      if (id && describeTaxRefusal(message, { action: "issue" }))
        navigate(documentPath(docKind, id, "review"));
      else if (id) setUnissued({ headerId: id, message });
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
        const input = {
          header_id: id,
          expected_version: header.row_version,
          book_id: header.book_id ?? bookId ?? "",
          accounting_date: todayIsoDate(),
          issue_date: todayIsoDate(),
        };
        const result = await issues.hold(input, (key) => issueInvoice(input, key));
        if (!receiptSucceeded(result)) {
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

  const customerChoices: PickerItem[] = customers.map((c) => ({ id: c.party_id!, label: c.name }));

  return (
    <div className="mx-auto flex w-full max-w-reading flex-col gap-6">
      <PageHeader title={editing ? `Edit draft ${words.noun}` : `New ${words.noun}`} />

      {loading ? (
        <LaneLoading />
      ) : contactsQuery.isError ? (
        <LoadFailed
          what="your customers"
          error={queryError(contactsQuery.error)}
          onRetry={() => void contactsQuery.refetch()}
        />
      ) : customers.length === 0 ? (
        <EmptyState
          icon="customers"
          message="No customers yet"
          action={
            <Button onClick={() => setAddingCustomer(true)}>
              <Plus aria-hidden="true" />
              New customer
            </Button>
          }
        />
      ) : (
        <>
          <Field label="Customer" required error={shown?.customer}>
            {(control) => (
              <EntityPicker<PickerItem>
                {...control}
                value={
                  partyId ? { id: partyId, label: partyName(contactsQuery.data, partyId) } : null
                }
                onChange={(customer) => setPartyId(customer?.id ?? "")}
                search={async (query) =>
                  customerChoices.filter((c) =>
                    c.label.toLowerCase().includes(query.trim().toLowerCase()),
                  )
                }
                placeholder="Choose a customer"
                searchPlaceholder="Search customers"
                emptyText="No customers found"
                footer={
                  <Button
                    variant="ghost"
                    size="compact"
                    className="w-full justify-start"
                    onClick={() => setAddingCustomer(true)}
                  >
                    <Plus aria-hidden="true" />
                    New customer
                  </Button>
                }
              />
            )}
          </Field>

          <section aria-labelledby="invoice-lines" className="flex flex-col gap-4">
            <SectionTitle
              icon="tasks"
              id="invoice-lines"
              aside={<span className="text-sm text-text-2">{effectiveCurrency}</span>}
            >
              Lines
            </SectionTitle>
            <ul className="m-0 flex list-none flex-col p-0">
              {lines.map((line, index) => {
                const lineErrors = shown?.lines[index];
                return (
                  <li
                    key={line.rowId}
                    role="group"
                    aria-label={`Line ${index + 1}`}
                    className="flex flex-col gap-3 border-b border-border py-4 first:pt-0"
                  >
                    <div className="flex items-end gap-2">
                      <Field
                        label="Description"
                        required
                        className="min-w-0 flex-1"
                        error={lineErrors?.description}
                      >
                        {(control) => (
                          <Input
                            {...control}
                            value={line.description}
                            autoComplete="off"
                            onChange={(event) =>
                              updateLine(line.rowId, { description: event.target.value })
                            }
                          />
                        )}
                      </Field>
                      {lines.length > 1 ? (
                        <Button
                          variant="ghost"
                          size="icon"
                          aria-label={`Remove line ${index + 1}`}
                          onClick={() =>
                            setLines((prev) => prev.filter((l) => l.rowId !== line.rowId))
                          }
                        >
                          <X aria-hidden="true" />
                        </Button>
                      ) : null}
                    </div>
                    <div className="grid grid-cols-2 gap-3">
                      <Field label="Quantity" required error={lineErrors?.quantity}>
                        {(control) => (
                          <Input
                            {...control}
                            inputMode="decimal"
                            value={line.quantity}
                            autoComplete="off"
                            className="tabular-nums"
                            onChange={(event) =>
                              updateLine(line.rowId, { quantity: event.target.value })
                            }
                          />
                        )}
                      </Field>
                      <Field label="Unit price" required error={lineErrors?.unit_price}>
                        {(control) => (
                          <Input
                            {...control}
                            inputMode="decimal"
                            value={line.unit_price}
                            autoComplete="off"
                            className="tabular-nums"
                            onChange={(event) =>
                              updateLine(line.rowId, { unit_price: event.target.value })
                            }
                          />
                        )}
                      </Field>
                    </div>
                  </li>
                );
              })}
            </ul>
            <Button className="self-start" onClick={() => setLines((prev) => [...prev, newLine()])}>
              <Plus aria-hidden="true" />
              Add line
            </Button>
          </section>

          <Disclosure
            key={detailsOpen ? "open" : "folded"}
            summary="More details"
            defaultOpen={detailsOpen}
          >
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <Field
                label="Due date"
                error={dueDateRefused ? "Enter a date, such as 2026-12-31." : null}
              >
                {(control) => (
                  <DatePicker
                    {...control}
                    value={dueDate || null}
                    onValueChange={(next) => setDueDate(next ?? "")}
                    onEntryError={(reason) => setDueDateRefused(reason !== null)}
                  />
                )}
              </Field>
              <Field label="Currency" required error={shown?.currency}>
                {(control) => (
                  <Input
                    {...control}
                    value={effectiveCurrency}
                    maxLength={8}
                    autoComplete="off"
                    onChange={(event) => setCurrency(event.target.value.toUpperCase())}
                  />
                )}
              </Field>
            </div>
            <Field label="Memo">
              {(control) => (
                <Input
                  {...control}
                  value={memo}
                  autoComplete="off"
                  onChange={(event) => setMemo(event.target.value)}
                />
              )}
            </Field>
            {lines.map((line, index) => (
              <ItemPicker
                key={line.rowId}
                label={lines.length > 1 ? `Item for line ${index + 1}` : "Item"}
                value={line.item ?? null}
                onChange={(choice) =>
                  setLines((prev) =>
                    prev.map((l) =>
                      l.rowId === line.rowId ? withItem(l, choice, effectiveCurrency) : l,
                    ),
                  )
                }
              />
            ))}
          </Disclosure>

          <div ref={refusalRef}>
            {error ? <InlineError message={error} /> : null}
            {unissued ? (
              <InlineError
                message={`Saved as a draft, not issued. ${unissued.message}`}
                action={
                  <Button
                    size="compact"
                    onClick={() => navigate(documentPath(docKind, unissued.headerId, "review"))}
                  >
                    Open the draft
                  </Button>
                }
              />
            ) : null}
          </div>

          <DecisionBar>
            {/* A phone has Back in the header, and no room for a fourth button. */}
            <Button
              variant="ghost"
              className="hidden sm:inline-flex"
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
              pending={busy === "preview"}
              disabled={busy !== "" && busy !== "preview"}
            >
              Preview
            </Button>
            <Button
              onClick={() => void submit("draft")}
              pending={busy === "draft"}
              disabled={busy !== "" && busy !== "draft"}
            >
              Save draft
            </Button>
            <Button
              variant="primary"
              onClick={() => {
                if (!problem()) setConfirming(true);
              }}
              pending={busy === "issue"}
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
                    <Button>Cancel</Button>
                  </DialogClose>
                  <Button variant="primary" onClick={() => void issueNow()}>
                    Issue {words.noun}
                  </Button>
                </>
              }
            />
          </Dialog>
        </>
      )}

      {addingCustomer ? (
        <NewCustomerDialog onClose={() => setAddingCustomer(false)} onCreated={setPartyId} />
      ) : null}
    </div>
  );
}
