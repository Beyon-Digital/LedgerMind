//! `screen.invoice-new` — an invoice or a quote, one question at a time:
//! customer, terms, lines, memo, then all of it. It saves the DRAFT via
//! `commercial.document.draft` (or `commercial.document.update` when editing an
//! existing draft); tax and issuing come on the review screen after it.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { carriedLineFields, formatMoney } from "@finops/api-client";
import {
  Button,
  EmptyState,
  ErrorState,
  FormField,
  Kv,
  Notice,
  TextField,
} from "@finops/ui-native";

import { usePrimaryBook } from "../../lib/finance";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { decimalMoney, formatQty, parseDec } from "../../lib/purchase-orders";
import { salesRefusal } from "../../lib/sales";
import {
  blankSalesLine,
  salesLineAmount,
  salesOrderTotal,
} from "../../lib/sales-order-form";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { DateField } from "../../components/date-field";
import {
  DeviceDraftList,
  KeepOnPhone,
  useDeviceDrafts,
} from "../../components/device-drafts";
import { unreachable } from "../../lib/device-drafts";
import { CurrencyCodePicker } from "../../components/business-pickers";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import { RowsSkeleton } from "../../components/skeletons";
import { Wizard, WizardReview, type WizardStep } from "../../components/wizard";
import {
  createCustomerParty,
  documentResultId,
  draftInvoice,
  getDocumentHeader,
  getDraftTaxPreview,
  getEntityProfile,
  listCommercialContacts,
  listDocumentLines,
  receiptError,
  receiptSucceeded,
  updateInvoiceDraft,
  type DocumentLine,
} from "./api";
import {
  documentWords,
  isIsoDate,
  validateCustomerInput,
  validateInvoiceInput,
  type InvoiceLineInput,
} from "./model";
import { FormLines, LineSheet } from "./FormLines";
import { Refused, answered, useEntryKey } from "../../lib/attempt-key";

/** Inline "new customer" — `commercial.party.create` with the customer
 * role; the new party_id is selected in the picker on success. */
function NewCustomerSheet({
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
  const tenant = useActiveTenant();
  const entry = useEntryKey("customer");
  const create = useMutation({
    meta: { success: "Customer added" },
    mutationFn: () =>
      createCustomerParty(
        { display_name: name.trim(), email: email.trim() || null },
        entry.key(),
      ),
    onSuccess: () => entry.settle(),
    onError: (reason) => entry.settle(reason),
  });
  const submit = async () => {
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
      await queryClient.invalidateQueries({
        queryKey: workspaceKeys.moneyCustomers(tenant),
      });
      onCreated(partyId, name.trim());
      setName("");
      setEmail("");
      onClose();
    } catch (reason) {
      setError(queryError(reason));
    }
  };
  return (
    <Sheet
      open={open}
      title="New customer"
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onPress={onClose}>
            Cancel
          </Button>
          <Button onPress={() => void submit()} loading={create.isPending}>
            Create customer
          </Button>
        </>
      }
    >
      <FormField label="Name">
        <TextField
          value={name}
          onChangeText={setName}
          placeholder="Northstar Labs"
          autoFocus
        />
      </FormField>
      <FormField label="Billing email" hint="Optional">
        <TextField
          value={email}
          onChangeText={setEmail}
          placeholder="billing@customer.com"
          keyboardType="email-address"
          autoCapitalize="none"
        />
      </FormField>
      {error ? <Notice tone="danger">{error}</Notice> : null}
    </Sheet>
  );
}

/** A line of the form. A line loaded from the saved draft keeps its stored
 * row so a save sends back what it carries (item, discount, account, source
 * reference and how its tax was settled) instead of dropping it. */
type EditableLine = InvoiceLineInput & { stored?: DocumentLine };

const blankLine = (): EditableLine => ({
  description: "",
  quantity: "1",
  unit_price: "",
});

/** Nothing has been written on it. */
const isBlank = (line: EditableLine): boolean =>
  !line.stored && !line.description.trim() && !line.unit_price.trim();

/** What is wrong with one line, by the form's own rule. */
const lineProblem = (line: EditableLine): string | null =>
  validateInvoiceInput({
    party_id: "-",
    currency: "-",
    due_date: "",
    lines: [line],
  });

/** The line as the shared line arithmetic reads it. A saved line keeps its
 * discount, which has no field here. */
const priced = (line: EditableLine) => ({
  ...blankSalesLine(0),
  quantity: line.quantity,
  unitPrice: line.unit_price,
  discount: line.stored?.discount_percent ?? "",
});

const discountWords = (line: EditableLine): string | null => {
  const percent = parseDec(line.stored?.discount_percent ?? "");
  return percent && percent.units > 0n ? `${formatQty(percent)}% off` : null;
};

/** The step a refusal is about, where its words say so. */
const REFUSED_AT: readonly (readonly [RegExp, string])[] = [
  [/party|customer/i, "who"],
  [/currency|due_date/i, "terms"],
  [/quantity|unit_price|draft_requires_lines|catalog_item|discount/i, "lines"],
];

export function InvoiceNewScreen({
  headerId: headerIdProp,
  kind = "INVOICE",
}: {
  /** What a new document is; an edited draft keeps its own kind. */
  kind?: "INVOICE" | "QUOTE";
  /** When set, this form edits the existing DRAFT instead of creating one
   * (`commercial.document.update` under the draft's row_version). */
  headerId?: string;
}): React.JSX.Element {
  const params = useLocalSearchParams<{ headerId?: string }>();
  const headerId = headerIdProp ?? params.headerId;
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;

  const draftQuery = useQuery({
    queryKey: [
      ...workspaceKeys.moneyDocument(headerId ?? "new", tenant),
      "header",
    ],
    staleTime: stale.feed,
    enabled: headerId != null,
    queryFn: ({ signal }) => getDocumentHeader(headerId ?? "", { signal }),
  });
  const draftLinesQuery = useQuery({
    queryKey: [
      ...workspaceKeys.moneyDocument(headerId ?? "new", tenant),
      "lines",
    ],
    staleTime: stale.feed,
    enabled: headerId != null && draftQuery.data != null,
    queryFn: ({ signal }) => listDocumentLines(headerId ?? "", { signal }),
  });

  const taxPreview = useQuery({
    queryKey: [
      ...workspaceKeys.moneyDocument(headerId ?? "new", tenant),
      "tax",
    ],
    staleTime: stale.feed,
    enabled: headerId != null && draftQuery.data != null,
    queryFn: ({ signal }) => getDraftTaxPreview(headerId ?? "", { signal }),
  });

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
  const [lines, setLines] = useState<EditableLine[]>([blankLine()]);
  const [hydrated, setHydrated] = useState(false);
  const [error, setError] = useState("");
  /** The last try may have been recorded: its error is a caution. */
  const [unsure, setUnsure] = useState(false);
  const [step, setStep] = useState("who");
  const [customerSheet, setCustomerSheet] = useState(false);
  /** The line in the sheet. It stays set while the sheet slides away. */
  const [sheet, setSheet] = useState({ at: 0, open: false });
  const [lineError, setLineError] = useState("");
  const queryClient = useQueryClient();

  const effectiveCurrency =
    currency ?? profileQuery.data?.functional_currency ?? "";
  const editing = headerId != null;

  const draft = draftQuery.data;
  const docKind = editing ? (draft?.kind ?? kind) : kind;
  const words = documentWords(docKind);
  const quote = docKind === "QUOTE";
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
            stored: l,
          }))
        : [blankLine()],
    );
  }

  const entry = useEntryKey("invoice");
  const save = useMutation({
    meta: { success: "Draft saved" },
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
                catalog_item_id: l.stored?.catalog_item_id ?? null,
                uom_code: l.stored?.uom_code ?? null,
                carried:
                  l.stored && taxPreview.data
                    ? carriedLineFields(l.stored, taxPreview.data)
                    : undefined,
              })),
            },
            draft.book_id,
          )
        : draftInvoice(
            bookId ?? "",
            {
              kind,
              party_id: partyId,
              currency: effectiveCurrency,
              due_date: dueDate.trim() || null,
              memo: memo.trim(),
              source_channel: "API",
              lines: lines.map((l) => ({
                description: l.description.trim(),
                quantity: l.quantity.trim(),
                unit_price: l.unit_price.trim(),
              })),
            },
            entry.key(),
          ),
    onSuccess: () => {
      // Recorded or refused, this try has its answer.
      entry.settle();
      void invalidateMoneyInWrites(queryClient, tenant);
    },
    onError: (reason) => entry.settle(reason),
  });

  // A new invoice can wait on this phone; a draft on the server is edited there.
  const phone = useDeviceDrafts("invoice");
  const mayKeep = !editing && !quote;
  const [offline, setOffline] = useState(false);
  const noLines = lines.length === 1 && isBlank(lines[0]!);
  const written =
    memo.trim() !== "" ||
    lines.some(
      (l) => l.description.trim() !== "" || l.unit_price.trim() !== "",
    );
  const keep = async () => {
    const kept = await phone.keep({
      kind: "invoice",
      partyId,
      currency,
      dueDate,
      memo,
      lines: lines.map(({ description, quantity, unit_price }) => ({
        description,
        quantity,
        unit_price,
      })),
      attempt: entry.held(),
    });
    if (kept) router.replace("/money/incoming" as never);
  };

  const problem = () => {
    // The one blank line a new form starts with is no line yet.
    const invalid = validateInvoiceInput({
      party_id: partyId || null,
      currency: effectiveCurrency,
      due_date: dueDate,
      lines: noLines ? [] : lines,
    });
    if (!invalid) return null;
    // The rules run in the order of the steps.
    const at = !partyId
      ? "who"
      : !effectiveCurrency.trim() ||
          (dueDate.trim() !== "" && !isIsoDate(dueDate))
        ? "terms"
        : "lines";
    return { at, invalid };
  };

  const submit = async () => {
    setError("");
    setUnsure(false);
    setOffline(false);
    const found = problem();
    if (found) {
      setStep(found.at);
      setError(found.invalid);
      return;
    }
    if (!bookId) {
      setError("No primary book is active for this workspace yet.");
      return;
    }
    if (editing && !taxPreview.data) {
      setError(
        taxPreview.isError
          ? "The tax on this draft's lines could not be read, so nothing was saved. Try again in a moment."
          : "The tax on this draft's lines is still loading. Try again in a moment.",
      );
      return;
    }
    try {
      const result = await save.mutateAsync();
      if (!receiptSucceeded(result)) {
        const reason = receiptError(result);
        setStep(
          REFUSED_AT.find(([about]) => about.test(reason))?.[1] ?? "check",
        );
        setError(salesRefusal(new Refused(reason), reason));
        return;
      }
      const nextHeaderId = editing
        ? draft?.header_id
        : documentResultId(result);
      await phone.sent();
      if (!nextHeaderId) {
        setUnsure(true);
        setError(
          `Draft saved but its id didn't come back — refresh the ${words.noun} list.`,
        );
        return;
      }
      if (quote) {
        // A quote is reviewed and issued on its own screen.
        router.replace(`/sales/quotes/${nextHeaderId}` as never);
        return;
      }
      // The form is done with: going back to it could save the invoice again.
      const review = `/money/invoices/${nextHeaderId}/review` as never;
      if (editing) router.push(review);
      else router.replace(review);
    } catch (reason) {
      setUnsure(!answered(reason));
      if (mayKeep && unreachable(reason)) {
        setOffline(true);
        setError("This invoice may not have been saved.");
      } else setError(queryError(reason));
    }
  };

  const customers = (contactsQuery.data ?? []).filter(
    (c) => c.party_id != null,
  );
  // The customers could not be read, but an invoice can still be written down.
  const cutOff = mayKeep && unreachable(contactsQuery.error);
  const loading =
    contactsQuery.isLoading ||
    profileQuery.isLoading ||
    book.isLoading ||
    (editing && (draftQuery.isLoading || draftLinesQuery.isLoading));
  const draftError = editing
    ? (draftQuery.error ?? draftLinesQuery.error)
    : null;
  const title = editing ? `Edit draft ${words.noun}` : `New ${words.noun}`;

  const customerOptions = customers.map((c) => ({
    value: c.party_id ?? c.id,
    label: c.name,
  }));
  // One chosen before, that the list does not have now, is still the choice.
  if (partyId && !customerOptions.some((c) => c.value === partyId))
    customerOptions.unshift({ value: partyId, label: "Chosen customer" });

  const money = (amount: string) => formatMoney(amount, effectiveCurrency);
  // The line being written is judged when its sheet is put away.
  const writing = (index: number) => sheet.open && index === sheet.at;
  const lineRows = (noLines ? [] : lines).map((line, index) => {
    const amount = salesLineAmount(priced(line));
    return {
      key: index,
      title: line.description.trim() || `Line ${index + 1}`,
      detail: [
        `${line.quantity.trim()} × ${money(line.unit_price)}`,
        discountWords(line),
      ]
        .filter(Boolean)
        .join(" · "),
      amount: amount ? money(decimalMoney(amount)) : null,
      problem: writing(index) ? undefined : (lineProblem(line) ?? undefined),
    };
  });
  const subtotal = noLines ? null : salesOrderTotal(lines.map(priced));
  const current = lines[sheet.at];
  const change = (patch: Partial<InvoiceLineInput>) => {
    setLineError("");
    setLines((prev) =>
      prev.map((l, i) => (i === sheet.at ? { ...l, ...patch } : l)),
    );
  };
  const openLine = (at: number) => {
    setError("");
    setLineError("");
    setSheet({ at, open: true });
  };
  const closeLine = () => {
    setSheet((s) => ({ ...s, open: false }));
    // An added line that was left blank was not wanted.
    setLines((prev) =>
      prev.length > 1
        ? prev.filter((l, i) => i !== sheet.at || !isBlank(l))
        : prev,
    );
  };

  const keepNotice =
    offline || (cutOff && written) ? (
      <KeepOnPhone onKeep={() => void keep()} failed={phone.failed} />
    ) : null;

  const steps: WizardStep[] = [
    {
      key: "who",
      title: "Who is it for?",
      content: (
        <>
          {mayKeep ? (
            <DeviceDraftList
              drafts={phone.drafts}
              describe={(kept) =>
                kept.memo ||
                kept.lines.find((l) => l.description)?.description ||
                "Invoice"
              }
              onOpen={(kept) => {
                phone.open(kept);
                setPartyId(kept.values.partyId);
                setCurrency(kept.values.currency);
                setDueDate(kept.values.dueDate);
                setMemo(kept.values.memo);
                setLines(
                  kept.values.lines.length ? kept.values.lines : [blankLine()],
                );
                entry.adopt(kept.values.attempt ?? null);
                setError("");
                setOffline(false);
                // It opens on all of it: what is missing is asked on saving.
                setStep("check");
              }}
            />
          ) : null}
          <View>
            <FormField label="Customer">
              <SearchPicker
                label="Customer"
                value={partyId}
                placeholder="Choose a customer"
                options={customerOptions}
                onChange={(next) => {
                  setPartyId(next);
                  setError("");
                }}
              />
            </FormField>
            <Button
              variant="ghost"
              icon="plus"
              onPress={() => setCustomerSheet(true)}
              style={{ alignSelf: "flex-start" }}
            >
              New customer
            </Button>
          </View>
          {cutOff && customers.length === 0 ? (
            <Notice tone="warning">
              Customers can’t be loaded now. You can choose one later.
            </Notice>
          ) : null}
          {keepNotice}
        </>
      ),
    },
    {
      key: "terms",
      title: "What are the terms?",
      content: (
        <>
          <View>
            <FormField label="Due date" hint="Optional">
              <DateField
                label="Due date"
                value={dueDate}
                placeholder="Pick a due date"
                required={false}
                onChange={setDueDate}
              />
            </FormField>
            <CurrencyCodePicker
              value={effectiveCurrency}
              onChange={(code) => {
                setCurrency(code);
                setError("");
              }}
            />
          </View>
          {keepNotice}
        </>
      ),
    },
    {
      key: "lines",
      title: "What are you charging for?",
      content: (
        <>
          <FormLines
            lines={lineRows.filter(
              (row) => !writing(row.key) || !isBlank(lines[row.key]!),
            )}
            onOpen={openLine}
            onAdd={() => {
              if (!noLines) setLines((prev) => [...prev, blankLine()]);
              openLine(noLines ? 0 : lines.length);
            }}
            total={
              subtotal ? { label: "Subtotal", value: money(subtotal) } : null
            }
          />
          {keepNotice}
        </>
      ),
    },
    {
      key: "memo",
      title: "Anything to add?",
      optional: true,
      content: (
        <>
          <FormField label="Memo" hint={`Shown on the ${words.noun}`}>
            <TextField
              value={memo}
              onChangeText={setMemo}
              placeholder="March services, PO 4471…"
            />
          </FormField>
          {keepNotice}
        </>
      ),
    },
    {
      key: "check",
      title: "All correct?",
      content: (
        <>
          {keepNotice}
          <WizardReview
            disabled={save.isPending}
            onEdit={(key) => {
              setError("");
              setStep(key);
            }}
            groups={[
              {
                step: "who",
                title: "Customer",
                rows: [
                  {
                    label: "Name",
                    value: customerOptions.find((c) => c.value === partyId)
                      ?.label,
                  },
                ],
              },
              {
                step: "terms",
                title: "Terms",
                rows: [
                  { label: "Due", value: dueDate ? shortDate(dueDate) : null },
                  { label: "Currency", value: effectiveCurrency },
                ],
              },
              {
                step: "lines",
                title: "Lines",
                rows: lineRows.map((row, index) => ({
                  // Two lines may say the same.
                  label:
                    lineRows.length > 1
                      ? `${index + 1}. ${row.title}`
                      : row.title,
                  value: row.amount ?? row.problem ?? row.detail,
                })),
              },
              {
                step: "memo",
                title: "Memo",
                rows: [{ label: "Memo", value: memo.trim() }],
              },
            ]}
          />
          {subtotal ? <Kv label="Subtotal" value={money(subtotal)} /> : null}
        </>
      ),
    },
  ];

  return (
    <>
      {loading || draftError || (!cutOff && customers.length === 0) ? (
        <ScreenShell title={title}>
          {loading ? (
            <RowsSkeleton label="Loading" />
          ) : draftError ? (
            <ErrorState
              title="Couldn’t load the draft"
              body={queryError(draftError)}
              onRetry={() => {
                void draftQuery.refetch();
                void draftLinesQuery.refetch();
              }}
            />
          ) : contactsQuery.isError ? (
            <ErrorState
              title="Customers unavailable"
              body={queryError(contactsQuery.error)}
              onRetry={() => void contactsQuery.refetch()}
            />
          ) : (
            <EmptyState
              icon="customers"
              title="No customers yet"
              action={
                <Button icon="plus" onPress={() => setCustomerSheet(true)}>
                  New customer
                </Button>
              }
            />
          )}
        </ScreenShell>
      ) : (
        <Wizard
          title={title}
          steps={steps}
          step={step}
          onStep={(key) => {
            setError("");
            setStep(key);
          }}
          onNext={(from) => {
            setError("");
            setUnsure(false);
            const found = cutOff ? null : problem();
            if (found?.at !== from) return true;
            setError(found.invalid);
            return false;
          }}
          finish={{ label: "Save draft", onPress: () => void submit() }}
          pending={save.isPending}
          error={error}
          errorTone={unsure ? "warning" : "danger"}
        />
      )}

      <LineSheet
        open={sheet.open}
        title={`Line ${sheet.at + 1}`}
        onClose={closeLine}
        onDone={() => {
          const wrong = current ? lineProblem(current) : null;
          if (wrong) setLineError(wrong);
          else closeLine();
        }}
        onRemove={
          lines.length > 1
            ? () => {
                setSheet((s) => ({ ...s, open: false }));
                setLines((prev) => prev.filter((_, i) => i !== sheet.at));
              }
            : undefined
        }
      >
        <FormField label="Description">
          <TextField
            value={current?.description ?? ""}
            onChangeText={(description) => change({ description })}
            placeholder="Design sprint, March"
          />
        </FormField>
        <View style={{ flexDirection: "row", gap: 12 }}>
          <View style={{ flex: 1 }}>
            <FormField label="Quantity">
              <TextField
                value={current?.quantity ?? ""}
                onChangeText={(quantity) => change({ quantity })}
                keyboardType="decimal-pad"
              />
            </FormField>
          </View>
          <View style={{ flex: 2 }}>
            <FormField
              label={
                effectiveCurrency
                  ? `Unit price (${effectiveCurrency})`
                  : "Unit price"
              }
            >
              <TextField
                value={current?.unit_price ?? ""}
                onChangeText={(unit_price) => change({ unit_price })}
                keyboardType="decimal-pad"
              />
            </FormField>
          </View>
        </View>
        {lineError ? <Notice tone="danger">{lineError}</Notice> : null}
      </LineSheet>

      <NewCustomerSheet
        open={customerSheet}
        onClose={() => setCustomerSheet(false)}
        onCreated={(party) => {
          setPartyId(party);
          setError("");
        }}
      />
    </>
  );
}
