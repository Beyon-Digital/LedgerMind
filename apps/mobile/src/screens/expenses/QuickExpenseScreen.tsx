//! A paid expense (requirement 4.4) in two short steps: how much, when and from
//! where, which is mostly filled in already; then what it was for, with the
//! vendor and the receipt when there are any. It is used daily, so it saves from
//! the second step, whose question repeats the amount. The receipt goes through
//! the same upload and document record as "Upload document"; money stays the
//! text the person typed.

import React, { useRef, useState } from "react";
import { View } from "react-native";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import {
  commandIdempotencyKey,
  formatAmount,
  scaledMoney,
  type MediaObject,
  businessToday,
} from "@finops/api-client";
import {
  Button,
  FormField,
  Notice,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import {
  DeviceDraftList,
  KeepOnPhone,
  useDeviceDrafts,
} from "../../components/device-drafts";
import { useDocumentSource } from "../../components/document-source";
import { SearchPicker } from "../../components/search-picker";
import { Wizard } from "../../components/wizard";
import { answered, useEntryKey } from "../../lib/attempt-key";
import { unreachable, type ExpenseDraft } from "../../lib/device-drafts";
import { uploadDocument, type PickedDocument } from "../../lib/documents";
import { usePrimaryBook } from "../../lib/finance";
import { registerEvidence } from "../../lib/money-out";
import { accountOptions, useChart, usePartyOptions } from "../../lib/pickers";
import { invalidateLedgerWrites, workspaceKeys } from "../../lib/query";
import { paymentRefusal } from "../../lib/payment-confirm";
import {
  MEMO_MAX,
  REFUSAL_WORDS,
  oneStepRefusal,
  recordExpense,
  type ExpenseInput,
} from "../../lib/standard";
import { useBankSummaries } from "../../lib/standard-hooks";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  NOTHING_SAID,
  creditShown,
  purchaseRefusal,
  useCreditPreview,
} from "../../lib/purchase-facts";
import { PurchaseTax } from "../../components/purchase-tax";
import { handBill } from "../../lib/purchases";

const AMOUNT = /^\d{1,24}(\.\d{1,4})?$/;

type StepKey = "amount" | "what";

/** Why it was not saved, in words. */
function whyNot(error: unknown): string {
  const refusal = oneStepRefusal(error);
  return refusal
    ? REFUSAL_WORDS[refusal]
    : (purchaseRefusal(error) ?? paymentRefusal(error) ?? queryError(error));
}

/** A refusal about the day, the account or its currency is put right on the
 * first step. */
const aboutTheAmount = (error: unknown): boolean =>
  error instanceof Error &&
  /period_closed|RATE_REQUIRED|foreign_currency/i.test(error.message);

interface Receipt {
  file: PickedDocument;
  /** Kept so a retry neither uploads nor records the file twice. */
  media?: MediaObject;
  evidenceId?: string;
}

async function fileReceipt(receipt: Receipt, bookId: string): Promise<string> {
  if (receipt.evidenceId) return receipt.evidenceId;
  const media = receipt.media ?? (await uploadDocument(receipt.file));
  receipt.media = media;
  const registered = await registerEvidence(
    {
      document_type: "RECEIPT",
      source_media_object_id: media.id,
      source_bucket: media.bucket,
      source_object_key: media.object_key,
      checksum_sha256: media.checksum_sha256,
      size_bytes: media.size_bytes,
      book_id: bookId,
      detail: {
        original_filename: media.original_filename ?? receipt.file.name,
      },
    },
    commandIdempotencyKey("document.evidence.register", {
      media: media.id,
      checksum: media.checksum_sha256,
    }),
  );
  const id = (registered.receipt.result as { evidence_id?: string } | null)
    ?.evidence_id;
  if (!id) throw new Error("The receipt could not be saved.");
  receipt.evidenceId = id;
  return id;
}

export function QuickExpenseScreen(): React.JSX.Element {
  const { typography } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const banks = useBankSummaries();
  const chart = useChart();
  const vendors = usePartyOptions("VENDOR");

  const [step, setStep] = useState<StepKey>("amount");
  const [amount, setAmount] = useState("");
  const [date, setDate] = useState(businessToday);
  const [chosenBank, setBank] = useState("");
  const [accountId, setAccountId] = useState("");
  const [vendorId, setVendorId] = useState("");
  const [memo, setMemo] = useState("");
  const [bought, setBought] = useState(NOTHING_SAID);
  const [receiptName, setReceiptName] = useState("");
  const receipt = useRef<Receipt | null>(null);
  // Two equal expenses are two expenses: the key belongs to this one.
  const entry = useEntryKey("purchases.expense.record");

  // No book balance means another currency or no ledger account: the server
  // would refuse an expense from it, so it is not offered.
  const active = (banks.data ?? []).filter(
    (a) => a.status === "ACTIVE" && a.book_balance !== null,
  );
  // With one account there is nothing to choose.
  const bankId =
    chosenBank || (active.length === 1 ? active[0]!.bank_account_id : "");
  const bank = active.find((a) => a.bank_account_id === bankId);
  const accounts = accountOptions(
    chart.data ?? [],
    ["EXPENSE"],
    bank?.funding_account_id,
  );
  const account = accounts.find((a) => a.value === accountId);
  const value = amount.trim();
  const paid = AMOUNT.test(value) && scaledMoney(value) > 0n;
  const credit = useCreditPreview(
    paid && date && bank
      ? { kind: "expense", date, currency: bank.currency, amount: value }
      : null,
    bought,
    vendorId,
  );
  const valid =
    !!bookId &&
    paid &&
    !!date &&
    !!bank &&
    !!account &&
    creditShown(bought, vendorId, credit);

  const asBill = () => {
    handBill({
      vendorId,
      date,
      accountId,
      memo: memo.trim(),
    });
    router.push("/purchases/bills/new" as never);
  };

  const phone = useDeviceDrafts("expense");
  const typed: ExpenseDraft = {
    kind: "expense",
    amount,
    date,
    bankId,
    accountId,
    vendorId,
    memo,
    bought,
    receipt: null,
    attempt: null,
  };
  const keep = async () => {
    const held = entry.held();
    const kept = await phone.keep({
      ...typed,
      receipt: receipt.current,
      attempt: held ? { key: held } : null,
    });
    if (!kept) return;
    if (router.canGoBack()) router.back();
    else router.replace("/home" as never);
  };
  const restore = (draft: ExpenseDraft) => {
    setAmount(draft.amount);
    setDate(draft.date);
    setBank(draft.bankId);
    setAccountId(draft.accountId);
    setVendorId(draft.vendorId);
    setMemo(draft.memo);
    setBought(draft.bought ?? NOTHING_SAID);
    receipt.current = draft.receipt;
    setReceiptName(draft.receipt?.file.name ?? "");
    entry.adopt(draft.attempt?.key ?? null);
  };

  const save = useMutation({
    meta: { success: "Expense saved" },
    mutationFn: async () => {
      if (!bookId || !bank || !account) throw new Error("Fill in the form.");
      const evidenceId = receipt.current
        ? await fileReceipt(receipt.current, bookId)
        : null;
      const input: ExpenseInput = {
        book_id: bookId,
        bank_account_id: bank.bank_account_id,
        expense_date: date,
        currency: bank.currency,
        amount: value,
        account_id: account.value,
        vendor_party_id: vendorId || null,
        memo: (
          memo.trim() ||
          vendors.find((v) => v.value === vendorId)?.label ||
          account.label
        ).slice(0, MEMO_MAX),
        evidence_id: evidenceId,
        bought,
      };
      return recordExpense(input, entry.key());
    },
    onSuccess: async () => {
      entry.settle();
      await phone.sent();
      await Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]);
      if (router.canGoBack()) router.back();
      else router.replace("/home" as never);
    },
    onError: (error) => {
      entry.settle(error);
      if (aboutTheAmount(error)) setStep("amount");
    },
  });

  const source = useDocumentSource("Receipt");
  const attach = async () => {
    const file = await source.choose();
    if (!file) return;
    receipt.current = { file };
    setReceiptName(file.name);
  };

  const cutOff = unreachable(banks.error) || unreachable(chart.error);
  const notSent = unreachable(save.error);
  const canKeep =
    notSent ||
    ((cutOff || unreachable(credit.error)) &&
      (value !== "" || memo.trim() !== "" || receiptName !== ""));
  const keepIt = canKeep ? (
    <KeepOnPhone onKeep={() => void keep()} failed={phone.failed} />
  ) : null;
  // The second step can be reached before these are known: it says so.
  const lacks = cutOff
    ? null
    : !paid
      ? "The amount is missing."
      : !date
        ? "The date is missing."
        : !bank && !banks.isLoading
          ? "The account it was paid from is missing."
          : null;

  const howMuch = (
    <>
      <DeviceDraftList
        drafts={phone.drafts}
        describe={(draft) => draft.memo || draft.amount || "Expense"}
        onOpen={(draft) => {
          phone.open(draft);
          restore(draft.values);
          save.reset();
        }}
      />
      <View>
        <FormField label={bank ? `Amount (${bank.currency})` : "Amount"}>
          <TextField
            accessibilityLabel="Amount"
            inputMode="decimal"
            autoFocus={amount === ""}
            placeholder="0.00"
            maxFontSizeMultiplier={1.4}
            value={amount}
            onChangeText={setAmount}
            invalid={value !== "" && !AMOUNT.test(value)}
            style={{
              fontSize: typography.money.fontSize,
              fontWeight: `${typography.money.fontWeight}`,
              fontVariant: ["tabular-nums"],
              paddingVertical: 14,
            }}
          />
        </FormField>
        <FormField label="Paid from">
          <SearchPicker
            label="Paid from"
            placeholder={banks.isLoading ? "Loading…" : "Choose a bank account"}
            value={bankId}
            options={active.map((a) => ({
              value: a.bank_account_id,
              label: a.display_name,
              subtitle: a.currency,
            }))}
            onChange={setBank}
          />
        </FormField>
        {banks.isError ? (
          <Notice
            tone="warning"
            style={{ marginBottom: 14 }}
            action={
              <Button
                variant="ghost"
                size="sm"
                onPress={() => void banks.refetch()}
              >
                Try again
              </Button>
            }
          >
            Couldn’t load bank accounts.
          </Notice>
        ) : null}
        <FormField label="Date">
          <DateField value={date} onChange={setDate} />
        </FormField>
      </View>
      {keepIt}
    </>
  );

  const whatFor = (
    <>
      {lacks ? (
        <Notice
          tone="warning"
          action={
            <Button variant="ghost" size="sm" onPress={() => setStep("amount")}>
              Fill it in
            </Button>
          }
        >
          {lacks}
        </Notice>
      ) : null}
      <View>
        <FormField label="Category">
          <SearchPicker
            label="Category"
            placeholder={chart.isLoading ? "Loading…" : "Choose an account"}
            value={accountId}
            options={accounts}
            onChange={setAccountId}
          />
        </FormField>
        <FormField label="Vendor">
          <SearchPicker
            label="Vendor"
            placeholder="Optional"
            clearLabel="No vendor"
            value={vendorId}
            options={vendors}
            onChange={setVendorId}
          />
        </FormField>
        <PurchaseTax
          value={bought}
          onChange={setBought}
          hasVendor={!!vendorId}
          preview={credit}
          disabled={save.isPending}
        />
        <FormField label="Memo">
          <TextField
            accessibilityLabel="Memo"
            maxLength={MEMO_MAX}
            placeholder="Optional"
            value={memo}
            onChangeText={setMemo}
          />
        </FormField>
        <Button
          variant="secondary"
          icon="upload"
          disabled={save.isPending}
          onPress={() => void attach()}
        >
          {receiptName ? `Receipt: ${receiptName}` : "Attach receipt"}
        </Button>
      </View>
      {keepIt}
      {oneStepRefusal(save.error) === "second_person" ? (
        <Button variant="secondary" onPress={asBill}>
          Enter as a bill
        </Button>
      ) : null}
    </>
  );

  return (
    <>
      <Wizard
        title="Expense"
        step={step}
        onStep={(next) => {
          // A refusal has been read by now. What was not sent can still be kept.
          if (!notSent) save.reset();
          setStep(next as StepKey);
        }}
        finish={{ label: "Save expense", onPress: () => save.mutate() }}
        pending={save.isPending}
        // Beside it, `KeepOnPhone` says that the server cannot be reached.
        error={
          notSent ? "Not saved yet." : save.error ? whyNot(save.error) : null
        }
        errorTone={answered(save.error) ? "danger" : "warning"}
        steps={[
          {
            key: "amount",
            title: "How much was it?",
            content: howMuch,
            // Out of reach, whatever is known can still be written down.
            ready:
              cutOff || (paid && !!date && (!!bank || active.length === 0)),
          },
          {
            key: "what",
            title:
              paid && bank
                ? `What was ${formatAmount(value, bank.currency)} for?`
                : "What was it for?",
            content: whatFor,
            ready: valid,
          },
        ]}
      />
      {source.sheet}
    </>
  );
}
