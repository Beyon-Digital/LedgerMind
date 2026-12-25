//! Enter a vendor bill by hand. "Save" drafts the BILL document, then registers
//! it; if only the register step fails the draft is kept and "Try again" re-runs
//! that step. "Save and approve" (for a person who may do every step) then
//! submits, approves and posts it, and says where it stopped. Totals are the
//! server's; nothing is worked out here.

import React, { useEffect, useRef, useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { describeTaxRefusal, formatMoney } from "@finops/api-client";
import {
  Button,
  ErrorState,
  haptic,
  Kv,
  NText,
  Notice,
  TextField,
  toast,
  useTheme,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { Disclosure } from "../../components/disclosure";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import { usePrimaryBook } from "../../lib/finance";
import { useIndia } from "../../lib/india-tax";
import { accountOptions, useChart, usePartyOptions } from "../../lib/pickers";
import { getCapabilityScope, getPreferences } from "../../lib/preferences";
import {
  getPurchaseOrder,
  getStockDefaults,
  listPoLines,
  listPurchaseOrders,
  orderBillLines,
  orderKeys,
  type PoLifecycle,
} from "../../lib/purchase-orders";
import {
  APPROVE_CAPABILITIES,
  approveBill,
  CURRENCIES,
  createVendor,
  draftManualBill,
  dropBill,
  hasBillErrors,
  heldBill,
  isRefusal,
  listBeneficiaries,
  listCatalogItems,
  purchaseKeys,
  readRegisterOutcome,
  registerManualBill,
  validateBill,
  type BillForm,
  type BillLineDraft,
} from "../../lib/purchases";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { documentResultId, receiptError, receiptSucceeded } from "../money/api";
import { BillTax, hasUnclaimedGst } from "../money-out/BillTax";
import { confirm, Field, Loading } from "./shared";
import { uuid } from "../../lib/attempt-key";

const BILLABLE: PoLifecycle[] = ["PARTIALLY_RECEIVED", "RECEIVED", "CLOSED"];

function AddVendorSheet({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: (partyId: string, name: string) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [opening] = useState(uuid);
  const epoch = useRef(0);
  const save = useMutation({
    mutationFn: () =>
      createVendor({ name, email }, `${opening}:${epoch.current}`),
    onSuccess: async (partyId) => {
      await client.invalidateQueries({
        queryKey: workspaceKeys.contacts(tenant),
      });
      onCreated(partyId, name.trim());
      onClose();
    },
    onError: (error) => {
      if (isRefusal(error)) epoch.current += 1;
    },
  });
  return (
    <Sheet
      open
      title="Add vendor"
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onPress={onClose}>
            Cancel
          </Button>
          <Button
            disabled={!name.trim() || save.isPending}
            loading={save.isPending}
            onPress={() => save.mutate()}
          >
            Save vendor
          </Button>
        </>
      }
    >
      <Field label="Name">
        <TextField
          accessibilityLabel="Vendor name"
          value={name}
          onChangeText={setName}
        />
      </Field>
      <Field label="Email">
        <TextField
          accessibilityLabel="Vendor email"
          keyboardType="email-address"
          autoCapitalize="none"
          value={email}
          onChangeText={setEmail}
        />
      </Field>
      {save.error ? (
        <Notice tone="danger">{queryError(save.error)}</Notice>
      ) : null}
    </Sheet>
  );
}

type Failure =
  | { kind: "invalid" | "draft" | "register"; message: string }
  | {
      kind: "conflict" | "already" | "approve";
      message: string;
      billId: string | null;
    };

const blankLine = (rowId: number): BillLineDraft => ({
  rowId,
  description: "",
  quantity: "1",
  unitPrice: "",
  accountId: "",
  itemId: "",
  uomCode: null,
  sourceLineRef: null,
});

export function BillNewScreen(): React.JSX.Element {
  const router = useRouter();
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const { po } = useLocalSearchParams<{ po?: string }>();
  const [start] = useState(heldBill);
  useEffect(dropBill, []);
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const chart = useChart();
  const vendors = usePartyOptions("VENDOR");
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
  });
  const items = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "catalog-items"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCatalogItems({ signal }),
  });

  const rowIds = useRef(1);
  const [vendorId, setVendorId] = useState(start?.vendorId ?? "");
  /** The vendor's name before the contacts list has it. */
  const [vendorName, setVendorName] = useState("");
  const [payeeId, setPayeeId] = useState("");
  const [vendorReference, setVendorReference] = useState("");
  const [invoiceDate, setInvoiceDate] = useState(start?.date ?? "");
  const [dueDate, setDueDate] = useState("");
  const [chosenCurrency, setCurrency] = useState<string | null>(null);
  const [memo, setMemo] = useState("");
  const [lines, setLines] = useState<BillLineDraft[]>(() => [
    {
      ...blankLine(0),
      description: start?.memo ?? "",
      accountId: start?.accountId ?? "",
    },
  ]);
  const [grni, setGrni] = useState<{ value: string; label: string } | null>(
    null,
  );
  const [addingVendor, setAddingVendor] = useState(false);
  const [orderId, setOrderId] = useState(po ?? "");
  const [filledFrom, setFilledFrom] = useState<string | null>(null);

  const [submitted, setSubmitted] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  /** The saved draft, once the document is drafted. */
  const [draftId, setDraftId] = useState<string | null>(null);
  const [showTax, setShowTax] = useState(false);
  /** Saving waits: some GST on the draft will not be claimed. */
  const [gstInCost, setGstInCost] = useState(false);
  const [gstSeen, setGstSeen] = useState(false);
  const seenTaxOf = useRef<string | null>(null);
  const india = useIndia();
  /** The registered bill: the form then only waits on approval. */
  const [savedBill, setSavedBill] = useState<string | null>(null);
  // Two equal bills are two bills: every key is this form's own.
  const [opening] = useState(uuid);
  const draftEpoch = useRef(0);
  const registerEpoch = useRef(0);
  const approveAttempts = useRef(0);
  /** Whether approval was asked for, so a retry carries on. */
  const approving = useRef(false);

  const currency = chosenCurrency ?? preferences.data?.base_currency ?? null;
  const payees = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "beneficiaries", vendorId],
    enabled: vendorId !== "",
    queryFn: ({ signal }) => listBeneficiaries(vendorId, { signal }),
  });
  const orders = useQuery({
    queryKey: [...orderKeys.root(tenant), "billable"],
    staleTime: stale.feed,
    queryFn: async ({ signal }) =>
      (
        await Promise.all(
          BILLABLE.map((lifecycle) =>
            listPurchaseOrders({ lifecycle, limit: 100 }, { signal }),
          ),
        )
      ).flatMap((page) => page.items),
  });
  const fromOrder = useQuery({
    queryKey: [...orderKeys.order(tenant, orderId), "for-bill", bookId],
    enabled: orderId !== "" && book.data !== undefined,
    queryFn: async ({ signal }) => {
      const [order, orderLines, defaults] = await Promise.all([
        getPurchaseOrder(orderId, { signal }),
        listPoLines(orderId, { signal }),
        bookId ? getStockDefaults(bookId, { signal }) : null,
      ]);
      if (!order) throw new Error("That order could not be found.");
      return {
        order,
        lines: orderBillLines(orderLines),
        grni: defaults?.accounts.grni ?? null,
      };
    },
  });
  // Fill the form once for each chosen order, never again while it is edited.
  useEffect(() => {
    const data = fromOrder.data;
    if (!data || filledFrom === data.order.po_id) return;
    setFilledFrom(data.order.po_id);
    setVendorId(data.order.party_id);
    setVendorName(data.order.vendor_name ?? "Vendor");
    setPayeeId("");
    setCurrency(data.order.currency);
    setGrni(
      data.grni
        ? {
            value: data.grni.account_id,
            label: data.grni.account_name,
          }
        : null,
    );
    if (data.lines.length > 0) {
      setLines(
        data.lines.map(({ toGrni, ...line }) => ({
          ...line,
          rowId: rowIds.current++,
          accountId: toGrni ? (data.grni?.account_id ?? "") : "",
        })),
      );
    }
  }, [fromOrder.data, filledFrom]);

  const form: BillForm = {
    vendorId,
    vendorReference,
    invoiceDate,
    dueDate,
    currency,
    memo,
    lines,
  };
  const found = validateBill(form);
  const errors = submitted ? found : { lines: {} };
  /** The draft's own fields freeze once it is saved. */
  const locked = draftId != null || busy;
  const fixed = savedBill != null || busy;
  /** The fields are saved and only the GST waits: they fold into a summary. */
  const reviewing = showTax && gstSeen && draftId != null && !savedBill;
  const canApprove = APPROVE_CAPABILITIES.every((capability) =>
    scope.data?.granted_capabilities.includes(capability),
  );

  const accounts = [
    ...accountOptions(
      (chart.data ?? []).filter(
        (a) => a.account_type.toUpperCase() === "EXPENSE",
      ),
      ["EXPENSE"],
    ),
    ...(grni ? [grni] : []),
  ];
  const vendorOptions =
    vendorId && !vendors.some((v) => v.value === vendorId)
      ? [{ value: vendorId, label: vendorName || "Vendor" }, ...vendors]
      : vendors;
  const vendorLabel =
    vendorOptions.find((v) => v.value === vendorId)?.label ?? "this vendor";

  const change = (rowId: number, patch: Partial<BillLineDraft>) =>
    setLines((prev) =>
      prev.map((l) => (l.rowId === rowId ? { ...l, ...patch } : l)),
    );

  const leave = async (path: string) => {
    await client.invalidateQueries({
      queryKey: purchaseKeys.moneyOut(tenant),
    });
    router.replace(path as never);
  };

  const done = (message: string) => {
    haptic.success();
    toast.success(message);
  };

  const approve = async (billId: string) => {
    const stopped = await approveBill(
      { billId, accountingDate: invoiceDate, bookId: bookId ?? "" },
      approveAttempts,
    );
    if (stopped == null) {
      await invalidateMoneyInWrites(client, tenant);
      done("Bill approved");
      await leave(`/money/bills/${billId}/approved`);
      return;
    }
    await client.invalidateQueries({
      queryKey: purchaseKeys.moneyOut(tenant),
    });
    setFailure({ kind: "approve", billId, message: stopped });
  };

  const register = async (headerId: string) => {
    const notYet = (why: string) =>
      setFailure({
        kind: "register",
        message: `Your draft is saved, but the bill isn't registered yet. ${why}`,
      });
    let result;
    try {
      // GST that would become cost is shown once before the bill is saved.
      if (india !== false && seenTaxOf.current !== headerId) {
        const look = await hasUnclaimedGst(client, tenant, headerId);
        seenTaxOf.current = headerId;
        if (look) {
          setShowTax(true);
          setGstInCost(true);
          setGstSeen(true);
          return;
        }
      }
      result = await registerManualBill(
        {
          headerId,
          vendorReference,
          invoiceDate,
          beneficiaryId: payeeId || null,
        },
        `${opening}:${registerEpoch.current}`,
      );
    } catch (error) {
      // Unknown outcome: the key stays, so a retry replays it.
      notYet(queryError(error));
      return;
    }
    if (!receiptSucceeded(result)) {
      registerEpoch.current += 1;
      const refusal = describeTaxRefusal(receiptError(result), {
        action: "register",
      });
      if (refusal) setShowTax(true);
      notYet(refusal ? refusal.sentence : receiptError(result));
      return;
    }
    const outcome = readRegisterOutcome(result);
    const reference = vendorReference.trim();
    switch (outcome.kind) {
      case "registered":
        if (approving.current) {
          setSavedBill(outcome.billId);
          await approve(outcome.billId);
          return;
        }
        done("Bill saved");
        await leave(`/money/bills/${outcome.billId}`);
        return;
      case "suspect":
        await leave(`/money/bills/${outcome.billId}/duplicate`);
        return;
      case "already":
        setFailure({
          kind: "already",
          billId: outcome.billId,
          message: `You already entered a bill from ${vendorLabel} with the reference "${reference}" and the same amount, so no second bill was created.`,
        });
        return;
      case "conflict":
        setFailure({
          kind: "conflict",
          billId: outcome.existingBillId,
          message: `You already have a bill from ${vendorLabel} with the reference "${reference}", but with a different amount or date. This one wasn't registered.`,
        });
        return;
      case "unknown":
        notYet("Check the bills list before trying again.");
    }
  };

  const save = async (andApprove: boolean) => {
    approving.current = andApprove;
    setSubmitted(true);
    setFailure(null);
    if (!savedBill && hasBillErrors(found)) {
      if (found.dueDate || found.currency) setDetailsOpen(true);
      setFailure({
        kind: "invalid",
        message: "Fix the fields marked, then save again.",
      });
      return;
    }
    if (!bookId) return;
    setBusy(true);
    try {
      if (savedBill) {
        await approve(savedBill);
        return;
      }
      let headerId = draftId;
      if (!headerId) {
        const drafted = await draftManualBill(
          form,
          bookId,
          `${opening}:${draftEpoch.current}`,
        );
        if (!receiptSucceeded(drafted)) {
          draftEpoch.current += 1;
          setFailure({
            kind: "draft",
            message: `Nothing was saved. ${receiptError(drafted)}`,
          });
          return;
        }
        headerId = documentResultId(drafted);
        if (!headerId) {
          setFailure({
            kind: "draft",
            message:
              "The draft was saved, but its reference didn't come back. Save again.",
          });
          return;
        }
        setDraftId(headerId);
      }
      await register(headerId);
    } catch (error) {
      setFailure({
        kind: "draft",
        message: `Nothing was saved. ${queryError(error)}`,
      });
    } finally {
      setBusy(false);
    }
  };

  const saveAndApprove = () =>
    confirm(
      "Save, approve and post this bill?",
      "Save and approve",
      () => void save(true),
    );

  const title = "Enter a bill";
  if (book.isLoading) {
    return (
      <ScreenShell title={title}>
        <Loading />
      </ScreenShell>
    );
  }
  if (book.error) {
    return (
      <ScreenShell title={title}>
        <ErrorState
          title="Couldn’t check this workspace’s books"
          body={queryError(book.error)}
          onRetry={() => void book.refetch()}
        />
      </ScreenShell>
    );
  }

  const open = (billId: string) =>
    router.push(`/money/bills/${billId}` as never);

  return (
    <ScreenShell
      title={title}
      scrollProps={{ keyboardShouldPersistTaps: "handled" }}
    >
      {reviewing ? (
        <View>
          <Kv label="Vendor" value={vendorLabel} />
          <Kv label="Vendor invoice number" value={vendorReference.trim()} />
          <Kv label="Invoice date" value={shortDate(invoiceDate)} />
        </View>
      ) : (
        <>
          {(orders.data ?? []).length > 0 ? (
            <Field label="Purchase order" disabled={locked}>
              <SearchPicker
                label="Purchase order"
                placeholder="Bill from purchase order"
                value={orderId}
                options={(orders.data ?? []).map((order) => ({
                  value: order.po_id,
                  label: [order.po_ref, order.vendor_name]
                    .filter(Boolean)
                    .join(" · "),
                  subtitle: formatMoney(order.committed_total, order.currency),
                }))}
                onChange={(next) => {
                  setFilledFrom(null);
                  setOrderId(next);
                }}
              />
            </Field>
          ) : null}
          {orderId && fromOrder.error ? (
            <Notice
              tone="danger"
              action={
                <Button
                  variant="ghost"
                  size="sm"
                  onPress={() => void fromOrder.refetch()}
                >
                  Try again
                </Button>
              }
            >
              {`Couldn’t fill in the bill from the order. ${queryError(fromOrder.error)}`}
            </Notice>
          ) : null}
          {fromOrder.data && fromOrder.data.lines.length === 0 ? (
            <Notice tone="neutral">Order fully billed</Notice>
          ) : null}

          <Field label="Vendor" error={errors.vendor} disabled={locked}>
            <SearchPicker
              label="Vendor"
              placeholder="Choose a vendor"
              value={vendorId}
              options={vendorOptions}
              onChange={(next) => {
                setVendorId(next);
                setPayeeId("");
              }}
            />
            <Button
              variant="ghost"
              size="sm"
              icon="plus"
              onPress={() => setAddingVendor(true)}
            >
              Add vendor
            </Button>
          </Field>
          <Field
            label="Vendor invoice number"
            error={errors.vendorReference}
            disabled={fixed}
          >
            <TextField
              accessibilityLabel="Vendor invoice number"
              autoCorrect={false}
              editable={!fixed}
              value={vendorReference}
              onChangeText={setVendorReference}
            />
          </Field>
          <Field
            label="Invoice date"
            error={errors.invoiceDate}
            disabled={fixed}
          >
            <DateField
              value={invoiceDate}
              onChange={setInvoiceDate}
              disabled={fixed}
            />
          </Field>

          {lines.map((line, index) => {
            const n = index + 1;
            const lineErrors = submitted ? found.lines[index] : undefined;
            return (
              <View key={line.rowId} accessibilityLabel={`Line ${n}`}>
                <NText variant="heading" color={colors.textPrimary}>
                  {`Line ${n}`}
                </NText>
                <Field
                  label="Description"
                  error={lineErrors?.description}
                  disabled={locked}
                >
                  <TextField
                    accessibilityLabel={`Description, line ${n}`}
                    editable={!locked}
                    value={line.description}
                    onChangeText={(description) =>
                      change(line.rowId, { description })
                    }
                  />
                </Field>
                <Field
                  label="Quantity"
                  error={lineErrors?.quantity}
                  disabled={locked}
                >
                  <TextField
                    accessibilityLabel={`Quantity, line ${n}`}
                    inputMode="decimal"
                    editable={!locked}
                    value={line.quantity}
                    onChangeText={(quantity) =>
                      change(line.rowId, { quantity })
                    }
                  />
                </Field>
                <Field
                  label={currency ? `Unit price (${currency})` : "Unit price"}
                  error={lineErrors?.unitPrice}
                  disabled={locked}
                >
                  <TextField
                    accessibilityLabel={`Unit price, line ${n}`}
                    inputMode="decimal"
                    editable={!locked}
                    value={line.unitPrice}
                    onChangeText={(unitPrice) =>
                      change(line.rowId, { unitPrice })
                    }
                  />
                </Field>
                <Field label="Expense account" disabled={locked}>
                  <SearchPicker
                    label={`Expense account, line ${n}`}
                    placeholder={
                      chart.isLoading ? "Loading…" : "Choose an account"
                    }
                    clearLabel="No account"
                    value={line.accountId}
                    options={accounts}
                    onChange={(accountId) => change(line.rowId, { accountId })}
                  />
                </Field>
                {lines.length > 1 && !locked ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    icon="close"
                    onPress={() =>
                      setLines((prev) =>
                        prev.filter((l) => l.rowId !== line.rowId),
                      )
                    }
                  >
                    {`Remove line ${n}`}
                  </Button>
                ) : null}
              </View>
            );
          })}
          <Button
            variant="secondary"
            icon="plus"
            disabled={locked}
            onPress={() =>
              setLines((prev) => [...prev, blankLine(rowIds.current++)])
            }
          >
            Add line
          </Button>

          <Disclosure
            key={detailsOpen ? "open" : "folded"}
            label="More details"
            defaultOpen={detailsOpen}
          >
            <Field label="Due date" error={errors.dueDate} disabled={locked}>
              <DateField
                value={dueDate}
                onChange={setDueDate}
                disabled={locked}
                required={false}
              />
            </Field>
            <Field label="Currency" error={errors.currency} disabled={locked}>
              <SearchPicker
                label="Currency"
                placeholder="Choose a currency"
                value={currency ?? ""}
                options={[
                  ...new Set([...CURRENCIES, ...(currency ? [currency] : [])]),
                ].map((code) => ({ value: code, label: code }))}
                onChange={setCurrency}
              />
            </Field>
            {vendorId ? (
              <Field label="Payee bank account" disabled={fixed}>
                <SearchPicker
                  label="Payee bank account"
                  placeholder="No payee chosen"
                  clearLabel="No payee"
                  value={payeeId}
                  options={(payees.data ?? [])
                    .filter((p) => !currency || p.currency === currency)
                    .map((p) => ({
                      value: p.beneficiary_id,
                      label: p.label,
                      subtitle:
                        p.details_stored === false
                          ? `${p.account_display} · Account number not stored`
                          : p.account_display,
                    }))}
                  onChange={setPayeeId}
                />
              </Field>
            ) : null}
            <Field label="Memo" disabled={locked}>
              <TextField
                accessibilityLabel="Memo"
                editable={!locked}
                value={memo}
                onChangeText={setMemo}
              />
            </Field>
            {(items.data ?? []).length > 0
              ? lines.map((line, index) => (
                  <Field
                    key={line.rowId}
                    label={
                      lines.length > 1 ? `Item for line ${index + 1}` : "Item"
                    }
                    disabled={locked}
                  >
                    <SearchPicker
                      label={
                        lines.length > 1 ? `Item for line ${index + 1}` : "Item"
                      }
                      placeholder="No item"
                      clearLabel="No item"
                      value={line.itemId}
                      options={(items.data ?? []).map((item) => ({
                        value: item.catalog_item_id,
                        label: item.label,
                        subtitle: item.sku,
                      }))}
                      onChange={(itemId) => {
                        const item = items.data?.find(
                          (i) => i.catalog_item_id === itemId,
                        );
                        const price = item?.prices.find(
                          (p) => p.currency === currency,
                        )?.unit_price;
                        change(line.rowId, {
                          itemId,
                          uomCode: item?.uom_code ?? null,
                          ...(item && !line.description.trim()
                            ? { description: item.label }
                            : {}),
                          ...(price && !line.unitPrice.trim()
                            ? { unitPrice: price }
                            : {}),
                        });
                      }}
                    />
                  </Field>
                ))
              : null}
          </Disclosure>
        </>
      )}

      {showTax && draftId && !savedBill ? (
        <BillTax
          headerId={draftId}
          onChanged={() => {
            setFailure(null);
            void hasUnclaimedGst(client, tenant, draftId)
              .then(setGstInCost)
              .catch(() => undefined);
          }}
        />
      ) : null}

      {!bookId ? <Notice tone="danger">No accounting book yet.</Notice> : null}
      {failure ? (
        <Notice
          tone="danger"
          action={
            "billId" in failure && failure.billId ? (
              <Button
                variant="ghost"
                size="sm"
                onPress={() => open(failure.billId as string)}
              >
                {failure.kind === "conflict"
                  ? "Open the existing bill"
                  : "Open the bill"}
              </Button>
            ) : undefined
          }
        >
          {failure.message}
        </Notice>
      ) : null}

      <Button
        block
        size="lg"
        disabled={busy || !bookId}
        loading={busy}
        onPress={() => void save(draftId != null && approving.current)}
      >
        {draftId && failure ? "Try again" : gstInCost ? "Save anyway" : "Save"}
      </Button>
      {canApprove && !draftId ? (
        <Button
          block
          variant="secondary"
          disabled={busy || !bookId}
          onPress={saveAndApprove}
        >
          Save and approve
        </Button>
      ) : null}
      {draftId && !savedBill ? (
        <Button
          block
          variant="ghost"
          disabled={busy}
          onPress={() => {
            setDraftId(null);
            setFailure(null);
            setShowTax(false);
            setGstInCost(false);
            setGstSeen(false);
          }}
        >
          Edit details
        </Button>
      ) : null}
      {addingVendor ? (
        <AddVendorSheet
          onClose={() => setAddingVendor(false)}
          onCreated={(partyId, name) => {
            setVendorId(partyId);
            setVendorName(name);
            setPayeeId("");
          }}
        />
      ) : null}
    </ScreenShell>
  );
}
