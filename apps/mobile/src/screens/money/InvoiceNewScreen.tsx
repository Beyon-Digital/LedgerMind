//! `screen.invoice-new` — collect the invoice spec (customer, due date,
//! lines, memo) and create the DRAFT via `commercial.document.draft`
//! (or `commercial.document.update` when editing an existing draft).
//! Decision layout: scrollable form + pinned primary action.

import React, { useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { carriedLineFields } from "@finops/api-client";
import {
  Button,
  DataCard,
  EmptyState,
  ErrorState,
  FormField,
  IconButton,
  NText,
  Surface,
  TextField,
  useTheme,
} from "@finops/ui-native";
import { radius } from "@finops/design-tokens";

import { activeTenantId } from "../../lib/workspace";
import { usePrimaryBook } from "../../lib/finance";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { DateField } from "../../components/date-field";
import {
  DeviceDraftList,
  KeepOnPhone,
  useDeviceDrafts,
} from "../../components/device-drafts";
import { unreachable } from "../../lib/device-drafts";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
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
  validateCustomerInput,
  validateInvoiceInput,
  type InvoiceLineInput,
} from "./model";
import { DecisionBar, FieldPicker, LaneLoading, LaneNotice } from "./shared";
import { useEntryKey } from "../../lib/attempt-key";

/** Inline "new customer" — `commercial.party.create` with the customer
 * role; the new party_id is selected in the picker on success. */
function NewCustomerSheet({
  open,
  noun,
  onClose,
  onCreated,
}: {
  noun: string;
  open: boolean;
  onClose: () => void;
  onCreated: (partyId: string, name: string) => void;
}): React.JSX.Element {
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [error, setError] = useState("");
  const queryClient = useQueryClient();
  const tenant = activeTenantId() ?? "default";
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
      subtitle={`Adds a customer to this workspace — available immediately on ${noun}s.`}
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
      <FormField
        label="Billing email"
        hint="Optional — invoices aren't emailed yet."
      >
        <TextField
          value={email}
          onChangeText={setEmail}
          placeholder="billing@customer.com"
          keyboardType="email-address"
          autoCapitalize="none"
        />
      </FormField>
      {error ? <LaneNotice tone="warning">{error}</LaneNotice> : null}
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
  const { colors } = useTheme();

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
  const [customerSheet, setCustomerSheet] = useState(false);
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

  const submit = async () => {
    setError("");
    setOffline(false);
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
        setError(receiptError(result));
        return;
      }
      const nextHeaderId = editing
        ? draft?.header_id
        : documentResultId(result);
      await phone.sent();
      if (!nextHeaderId) {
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
      if (mayKeep && unreachable(reason)) setOffline(true);
      else setError(queryError(reason));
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

  return (
    <ScreenShell
      route="/money/incoming"
      title={editing ? `Edit draft ${words.noun}` : `New ${words.noun}`}
      scroll={false}
    >
      <View style={{ flex: 1 }}>
        <ScrollView
          contentContainerStyle={styles.body}
          keyboardShouldPersistTaps="handled"
        >
          {loading ? (
            <LaneLoading />
          ) : contactsQuery.isError && !cutOff ? (
            <ErrorState
              title="Customers unavailable"
              body={queryError(contactsQuery.error)}
              onRetry={() => void contactsQuery.refetch()}
            />
          ) : customers.length === 0 && !cutOff ? (
            <EmptyState
              icon="customers"
              title="No customers yet"
              body={`${quote ? "A quote" : "An invoice"} needs a customer — create the first one.`}
              action={
                <Button
                  variant="secondary"
                  icon="plus"
                  onPress={() => setCustomerSheet(true)}
                >
                  New customer
                </Button>
              }
            />
          ) : (
            <>
              {mayKeep ? (
                <DeviceDraftList
                  drafts={phone.drafts}
                  describe={(draft) =>
                    draft.memo ||
                    draft.lines.find((l) => l.description)?.description ||
                    "Invoice"
                  }
                  onOpen={(draft) => {
                    phone.open(draft);
                    setPartyId(draft.values.partyId);
                    setCurrency(draft.values.currency);
                    setDueDate(draft.values.dueDate);
                    setMemo(draft.values.memo);
                    setLines(draft.values.lines);
                    entry.adopt(draft.values.attempt ?? null);
                    setError("");
                    setOffline(false);
                  }}
                />
              ) : null}
              {offline || (cutOff && written) ? (
                <KeepOnPhone onKeep={() => void keep()} failed={phone.failed} />
              ) : null}
              <DataCard icon="customers" title="Customer & terms">
                <FormField label="Customer">
                  <View
                    style={{
                      flexDirection: "row",
                      gap: 10,
                      alignItems: "center",
                    }}
                  >
                    <View style={{ flex: 1 }}>
                      <FieldPicker
                        value={partyId}
                        placeholder="Choose a customer…"
                        options={customers.map((c) => ({
                          value: c.party_id ?? c.id,
                          label: c.name,
                        }))}
                        onChange={setPartyId}
                      />
                    </View>
                    <Button
                      variant="secondary"
                      size="sm"
                      onPress={() => setCustomerSheet(true)}
                    >
                      New
                    </Button>
                  </View>
                </FormField>
                <FormField label="Currency">
                  <TextField
                    value={effectiveCurrency}
                    onChangeText={(v) => setCurrency(v.toUpperCase())}
                    placeholder={
                      profileQuery.data?.functional_currency ?? "INR"
                    }
                    autoCapitalize="characters"
                    maxLength={8}
                  />
                </FormField>
                <FormField label="Due date" hint="Optional">
                  <DateField
                    value={dueDate}
                    placeholder="Pick a due date"
                    required={false}
                    onChange={setDueDate}
                  />
                </FormField>
                <FormField
                  label="Memo"
                  hint={`Shown on the ${words.noun} — optional`}
                >
                  <TextField
                    value={memo}
                    onChangeText={setMemo}
                    placeholder="March services, PO 4471…"
                  />
                </FormField>
              </DataCard>

              <DataCard
                icon="tasks"
                title="Lines"
                subtitle="Description, quantity and unit price — tax and totals are calculated on issue."
              >
                {lines.map((line, index) => (
                  <Surface
                    key={index}
                    style={[
                      styles.lineCard,
                      { backgroundColor: colors.surfaceSecondary },
                    ]}
                  >
                    <View
                      style={{ flexDirection: "row", alignItems: "center" }}
                    >
                      <NText
                        variant="smallMedium"
                        color={colors.textSecondary}
                        style={{ flex: 1 }}
                      >
                        Line {index + 1}
                      </NText>
                      <IconButton
                        icon="close"
                        accessibilityLabel={`Remove line ${index + 1}`}
                        variant="ghost"
                        size={32}
                        onPress={() =>
                          setLines((prev) => prev.filter((_, i) => i !== index))
                        }
                        disabled={lines.length <= 1}
                      />
                    </View>
                    <FormField label="Description">
                      <TextField
                        value={line.description}
                        onChangeText={(v) =>
                          setLines((prev) =>
                            prev.map((l, i) =>
                              i === index ? { ...l, description: v } : l,
                            ),
                          )
                        }
                        placeholder="Design sprint, March"
                      />
                    </FormField>
                    <View style={{ flexDirection: "row", gap: 10 }}>
                      <View style={{ flex: 1 }}>
                        <FormField label="Qty">
                          <TextField
                            value={line.quantity}
                            onChangeText={(v) =>
                              setLines((prev) =>
                                prev.map((l, i) =>
                                  i === index ? { ...l, quantity: v } : l,
                                ),
                              )
                            }
                            keyboardType="decimal-pad"
                            placeholder="1"
                          />
                        </FormField>
                      </View>
                      <View style={{ flex: 2 }}>
                        <FormField
                          label={`Unit price (${effectiveCurrency || "—"})`}
                        >
                          <TextField
                            value={line.unit_price}
                            onChangeText={(v) =>
                              setLines((prev) =>
                                prev.map((l, i) =>
                                  i === index ? { ...l, unit_price: v } : l,
                                ),
                              )
                            }
                            keyboardType="decimal-pad"
                            placeholder="0.0000"
                          />
                        </FormField>
                      </View>
                    </View>
                  </Surface>
                ))}
                <Button
                  variant="ghost"
                  icon="plus"
                  size="sm"
                  onPress={() => setLines((prev) => [...prev, blankLine()])}
                >
                  Add line
                </Button>
              </DataCard>

              {error ? <LaneNotice tone="warning">{error}</LaneNotice> : null}
            </>
          )}
        </ScrollView>

        <DecisionBar
          note={
            quote
              ? undefined
              : "Saves a draft — the customer can't see it and nothing posts until you review and issue."
          }
        >
          <Button
            variant="ghost"
            onPress={() => {
              if (quote) {
                router.back();
                return;
              }
              router.push(
                (editing && draft
                  ? `/money/invoices/${draft.header_id}/review`
                  : words.list) as never,
              );
            }}
          >
            Cancel
          </Button>
          <Button
            icon="check"
            style={{ flex: 1 }}
            onPress={() => void submit()}
            loading={save.isPending}
          >
            {editing ? "Save & review" : `Review ${words.noun}`}
          </Button>
        </DecisionBar>
      </View>

      <NewCustomerSheet
        noun={words.noun}
        open={customerSheet}
        onClose={() => setCustomerSheet(false)}
        onCreated={(party) => setPartyId(party)}
      />
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  body: { paddingBottom: 20, gap: 14 },
  lineCard: { borderRadius: radius.card, padding: 12, marginBottom: 10 },
});
