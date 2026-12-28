//! Enter a vendor bill by hand, one question at a time. "Save" drafts the BILL
//! document, then registers it; if only the register step fails the draft is
//! kept and "Try again" re-runs that step. "Save and approve" (for a person who
//! may do every step) then submits, approves and posts it, and says where it
//! stopped. GST that would become cost adds a last step before the bill is
//! registered. Only the lines are added up here; tax is the server's.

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
  Notice,
  TextField,
  toast,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import { RowsSkeleton } from "../../components/skeletons";
import { Wizard, WizardReview, type WizardStep } from "../../components/wizard";
import { usePrimaryBook } from "../../lib/finance";
import { useIndia } from "../../lib/india-tax";
import { accountOptions, useChart, usePartyOptions } from "../../lib/pickers";
import { getCapabilityScope, getPreferences } from "../../lib/preferences";
import {
  blankOrderLine,
  getPurchaseOrder,
  getStockDefaults,
  listPoLines,
  listPurchaseOrders,
  orderBillLines,
  orderKeys,
  orderLineAmount,
  orderTotal,
  type PoLifecycle,
} from "../../lib/purchase-orders";
import {
  APPROVE_CAPABILITIES,
  approveBill,
  CURRENCIES,
  createVendor,
  draftManualBill,
  dropBill,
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
import { LineList, LineSheet, Pair, useLineEditor } from "./lines";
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
  | {
      kind: "invalid" | "draft" | "register";
      message: string;
      /** No answer came: the bill may be registered. */
      unsure?: boolean;
    }
  | {
      kind: "conflict" | "already" | "approve";
      message: string;
      billId: string | null;
    };

const STEPS = ["vendor", "details", "lines", "extras", "review", "tax"];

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
  const [lines, setLines] = useState<BillLineDraft[]>(() =>
    start?.memo || start?.accountId
      ? [
          {
            ...blankLine(0),
            description: start.memo,
            accountId: start.accountId,
          },
        ]
      : [],
  );
  const [grni, setGrni] = useState<{ value: string; label: string } | null>(
    null,
  );
  const [addingVendor, setAddingVendor] = useState(false);
  const [orderId, setOrderId] = useState(po ?? "");
  const [filledFrom, setFilledFrom] = useState<string | null>(null);

  // A vendor handed over with the bill is not asked for again.
  const [at, setAt] = useState(start?.vendorId ? "details" : "vendor");
  /** The steps somebody tried to leave: their mistakes show. */
  const [tried, setTried] = useState<readonly string[]>([]);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  /** The saved draft, once the document is drafted. */
  const [draftId, setDraftId] = useState<string | null>(null);
  const [showTax, setShowTax] = useState(false);
  /** Saving waits: some GST on the draft will not be claimed. */
  const [gstInCost, setGstInCost] = useState(false);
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
  /** The steps that cannot be left as they are. */
  const wrong = [
    ...(found.vendor ? ["vendor"] : []),
    ...(found.vendorReference ||
    found.invoiceDate ||
    found.dueDate ||
    found.currency
      ? ["details"]
      : []),
    ...(lines.length === 0 || Object.keys(found.lines).length > 0
      ? ["lines"]
      : []),
  ];
  const errors: Partial<typeof found> = tried.includes(at) ? found : {};
  /** The draft's own fields freeze once it is saved. */
  const locked = draftId != null || busy;
  const fixed = savedBill != null || busy;
  const taxed = showTax && draftId != null && !savedBill;
  const step = at === "tax" && !taxed ? "review" : at;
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

  const editor = useLineEditor({
    lines,
    onLines: setLines,
    blank: () => blankLine(rowIds.current++),
    untouched: (line) =>
      !line.description.trim() &&
      !line.unitPrice.trim() &&
      !line.accountId &&
      !line.itemId,
    wrong: (line) => found.lines[lines.indexOf(line)] !== undefined,
  });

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
    const notYet = (why: string, unsure = false) =>
      setFailure({
        kind: "register",
        unsure,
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
          setAt("tax");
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
      notYet(queryError(error), !isRefusal(error));
      return;
    }
    if (!receiptSucceeded(result)) {
      registerEpoch.current += 1;
      const refusal = describeTaxRefusal(receiptError(result), {
        action: "register",
      });
      if (refusal) {
        setShowTax(true);
        setAt("tax");
      }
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
        // The number is what sets this bill apart, and can still be changed.
        setAt("details");
        setFailure({
          kind: "conflict",
          billId: outcome.existingBillId,
          message: `You already have a bill from ${vendorLabel} with the reference "${reference}", but with a different amount or date. This one wasn't registered.`,
        });
        return;
      case "unknown":
        notYet("Check the bills list before trying again.", true);
    }
  };

  const save = async (andApprove: boolean) => {
    approving.current = andApprove;
    setFailure(null);
    if (!savedBill && wrong[0]) {
      setTried(wrong);
      setAt(wrong[0]);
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

  /** Goes on only from a step that is right. */
  const leaveStep = (from: string): boolean => {
    if (!wrong.includes(from)) return true;
    setTried((before) => [...before, from]);
    const first = lines.find((_, index) => found.lines[index]);
    if (from === "lines" && first) editor.fix(first.rowId);
    return false;
  };
  const show = (next: string) => {
    // Going on means it was dealt with; going back is to deal with it.
    if (STEPS.indexOf(next) > STEPS.indexOf(step)) setFailure(null);
    setAt(next);
  };

  const money = (amount: string) => formatMoney(amount, currency);
  const priced = lines.map(({ rowId, quantity, unitPrice }) => ({
    ...blankOrderLine(rowId),
    quantity,
    unitPrice,
  }));
  const lineAmount = (index: number) => {
    const amount = orderLineAmount(priced[index]!);
    return amount ? money(amount) : null;
  };
  const sum = lines.length > 0 ? orderTotal(priced) : null;
  const total = sum ? money(sum) : null;
  const payeeOptions = (payees.data ?? [])
    .filter((p) => !currency || p.currency === currency)
    .map((p) => ({
      value: p.beneficiary_id,
      label: p.label,
      subtitle:
        p.details_stored === false
          ? `${p.account_display} · Account number not stored`
          : p.account_display,
    }));

  const failedBill = failure && "billId" in failure ? failure.billId : null;
  /** What can be done about a draft that did not become a bill. */
  const afterFailure = (
    <>
      {failure && failedBill ? (
        <Button
          block
          variant="secondary"
          onPress={() => router.push(`/money/bills/${failedBill}` as never)}
        >
          {failure.kind === "conflict"
            ? "Open the existing bill"
            : "Open the bill"}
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
            setAt("details");
          }}
        >
          Edit details
        </Button>
      ) : null}
    </>
  );

  const steps: WizardStep[] = [
    {
      key: "vendor",
      title: "Who is it from?",
      // The order is about to fill in the vendor and the lines.
      ready: !fromOrder.isLoading,
      content: (
        <View>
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
            <View style={{ alignItems: "flex-start", marginTop: 4 }}>
              <Button
                variant="ghost"
                size="sm"
                icon="plus"
                disabled={locked}
                onPress={() => setAddingVendor(true)}
              >
                Add vendor
              </Button>
            </View>
          </Field>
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
          {fromOrder.isLoading ? (
            <RowsSkeleton label="Filling in the order" rows={1} />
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
        </View>
      ),
    },
    {
      key: "details",
      title: "What does the bill say?",
      content: (
        <View>
          <Field
            label="Vendor invoice number"
            error={errors.vendorReference}
            disabled={fixed}
          >
            <TextField
              accessibilityLabel="Vendor invoice number"
              autoCorrect={false}
              editable={!fixed}
              invalid={!!errors.vendorReference}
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
          {failure?.kind === "conflict" ? (
            <View style={{ gap: 10 }}>{afterFailure}</View>
          ) : null}
        </View>
      ),
    },
    {
      key: "lines",
      title: "What is it for?",
      content: (
        <LineList
          rows={lines.map((line, index) => ({
            rowId: line.rowId,
            title: line.description.trim() || "New line",
            detail: [
              line.unitPrice.trim()
                ? `${line.quantity} × ${money(line.unitPrice)}`
                : null,
              accounts.find((a) => a.value === line.accountId)?.label,
            ]
              .filter(Boolean)
              .join(" · "),
            amount: lineAmount(index),
            unfinished:
              tried.includes("lines") && found.lines[index] !== undefined,
          }))}
          totalLabel="Lines total"
          total={total}
          error={
            tried.includes("lines") && lines.length === 0
              ? "Add at least one line."
              : null
          }
          locked={locked}
          onOpen={editor.open}
          onAdd={editor.add}
        />
      ),
    },
    {
      key: "extras",
      title: "Anything to add?",
      optional: true,
      content: (
        <View>
          {vendorId ? (
            <Field label="Payee bank account" disabled={fixed}>
              <SearchPicker
                label="Payee bank account"
                placeholder="No payee chosen"
                clearLabel="No payee"
                value={payeeId}
                options={payeeOptions}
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
        </View>
      ),
    },
    {
      key: "review",
      title: "All correct?",
      ready: !!bookId,
      content: (
        <>
          <WizardReview
            disabled={busy}
            onEdit={show}
            groups={[
              {
                step: "vendor",
                title: "From",
                rows: [
                  { label: "Vendor", value: vendorId ? vendorLabel : null },
                  {
                    label: "Purchase order",
                    value: fromOrder.data?.order.po_ref,
                  },
                ],
              },
              {
                step: "details",
                title: "Bill",
                rows: [
                  {
                    label: "Vendor invoice number",
                    value: vendorReference.trim(),
                  },
                  {
                    label: "Invoice date",
                    value: invoiceDate && shortDate(invoiceDate),
                  },
                  { label: "Due date", value: dueDate && shortDate(dueDate) },
                  { label: "Currency", value: currency },
                ],
              },
              {
                step: "lines",
                title: "Lines",
                rows: [
                  ...lines.map((line, index) => ({
                    label: `${index + 1}. ${line.description.trim()}`,
                    value: lineAmount(index),
                  })),
                  { label: "Lines total", value: total },
                ],
              },
              {
                step: "extras",
                title: "More details",
                rows: [
                  {
                    label: "Payee bank account",
                    value: payeeOptions.find((p) => p.value === payeeId)?.label,
                  },
                  { label: "Memo", value: memo.trim() },
                ],
              },
            ]}
          />
          {canApprove && !draftId ? (
            <Button
              block
              variant="ghost"
              disabled={busy || !bookId}
              onPress={saveAndApprove}
            >
              Save and approve
            </Button>
          ) : null}
          {afterFailure}
        </>
      ),
    },
  ];
  if (taxed && draftId) {
    steps.push({
      key: "tax",
      title: "Is the tax right?",
      ready: !!bookId,
      content: (
        <>
          <View>
            <Kv label="Vendor" value={vendorLabel} />
            <Kv label="Vendor invoice number" value={vendorReference.trim()} />
            <Kv label="Invoice date" value={shortDate(invoiceDate)} />
          </View>
          <BillTax
            headerId={draftId}
            onChanged={() => {
              setFailure(null);
              void hasUnclaimedGst(client, tenant, draftId)
                .then(setGstInCost)
                .catch(() => undefined);
            }}
          />
          {afterFailure}
        </>
      ),
    });
  }

  return (
    <>
      <Wizard
        title={title}
        steps={steps}
        step={step}
        onStep={show}
        onNext={leaveStep}
        pending={busy}
        error={failure?.message ?? (bookId ? null : "No accounting book yet.")}
        errorTone={
          failure && "unsure" in failure && failure.unsure
            ? "warning"
            : "danger"
        }
        finish={{
          label:
            savedBill || (draftId && failure)
              ? "Try again"
              : gstInCost
                ? "Save anyway"
                : "Save",
          onPress: () => void save(draftId != null && approving.current),
        }}
      />
      <LineSheet
        line={editor.line}
        number={editor.number}
        locked={locked}
        onRemove={editor.remove}
        onClose={editor.close}
        onDone={editor.done}
      >
        {(line, n) => {
          const lineErrors =
            editor.checked || tried.includes("lines")
              ? found.lines[n - 1]
              : undefined;
          return (
            <View>
              {(items.data ?? []).length > 0 ? (
                <Field label="Item" disabled={locked}>
                  <SearchPicker
                    label={`Item, line ${n}`}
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
              ) : null}
              <Field
                label="Description"
                error={lineErrors?.description}
                disabled={locked}
              >
                <TextField
                  accessibilityLabel={`Description, line ${n}`}
                  editable={!locked}
                  invalid={!!lineErrors?.description}
                  value={line.description}
                  onChangeText={(description) =>
                    change(line.rowId, { description })
                  }
                />
              </Field>
              <Pair>
                <Field
                  label="Quantity"
                  error={lineErrors?.quantity}
                  disabled={locked}
                >
                  <TextField
                    accessibilityLabel={`Quantity, line ${n}`}
                    inputMode="decimal"
                    editable={!locked}
                    invalid={!!lineErrors?.quantity}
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
                    invalid={!!lineErrors?.unitPrice}
                    value={line.unitPrice}
                    onChangeText={(unitPrice) =>
                      change(line.rowId, { unitPrice })
                    }
                  />
                </Field>
              </Pair>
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
            </View>
          );
        }}
      </LineSheet>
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
    </>
  );
}
