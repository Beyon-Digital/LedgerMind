//! A paid expense in one step (requirement 4.4): amount, date, what it was paid
//! from, the category account, optionally the vendor and the receipt. The
//! receipt goes through the same upload and document record as "Upload
//! document"; money stays the text the person typed.

import React, { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import {
  commandIdempotencyKey,
  scaledMoney,
  type MediaObject,
} from "@finops/api-client";
import { Button, FormField, Notice, TextField } from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import {
  DeviceDraftList,
  KeepOnPhone,
  useDeviceDrafts,
} from "../../components/device-drafts";
import { useDocumentSource } from "../../components/document-source";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { useEntryKey } from "../../lib/attempt-key";
import { unreachable, type ExpenseDraft } from "../../lib/device-drafts";
import { uploadDocument, type PickedDocument } from "../../lib/documents";
import { usePrimaryBook } from "../../lib/finance";
import { registerEvidence } from "../../lib/money-out";
import { accountOptions, useChart, usePartyOptions } from "../../lib/pickers";
import { invalidateLedgerWrites, workspaceKeys } from "../../lib/query";
import { MEMO_MAX, recordExpense, type ExpenseInput } from "../../lib/standard";
import { useBankSummaries } from "../../lib/standard-hooks";
import { useActiveTenant } from "../../lib/ui-hooks";
import { RefusalNotice } from "../banking/RefusalNotice";
import {
  NOTHING_SAID,
  creditShown,
  useCreditPreview,
} from "../../lib/purchase-facts";
import { PurchaseTax } from "../../components/purchase-tax";
import { handBill } from "../../lib/purchases";

const AMOUNT = /^\d{1,24}(\.\d{1,4})?$/;

function today(): string {
  const now = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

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
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const banks = useBankSummaries();
  const chart = useChart();
  const vendors = usePartyOptions("VENDOR");

  const [amount, setAmount] = useState("");
  const [date, setDate] = useState(today);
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
    onError: (error) => entry.settle(error),
  });

  const source = useDocumentSource("Receipt");
  const attach = async () => {
    const file = await source.choose();
    if (!file) return;
    receipt.current = { file };
    setReceiptName(file.name);
  };

  return (
    <ScreenShell route="/purchases/expenses/new" title="Expense">
      <DeviceDraftList
        drafts={phone.drafts}
        describe={(draft) => draft.memo || draft.amount || "Expense"}
        onOpen={(draft) => {
          phone.open(draft);
          restore(draft.values);
          save.reset();
        }}
      />
      <FormField label={bank ? `Amount (${bank.currency})` : "Amount"}>
        <TextField
          accessibilityLabel="Amount"
          inputMode="decimal"
          placeholder="0.0000"
          value={amount}
          onChangeText={setAmount}
          invalid={value !== "" && !AMOUNT.test(value)}
        />
      </FormField>
      <FormField label="Date">
        <DateField value={date} onChange={setDate} />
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
      {unreachable(save.error) ||
      ((unreachable(banks.error) ||
        unreachable(chart.error) ||
        unreachable(credit.error)) &&
        (value !== "" || memo.trim() !== "" || receiptName !== "")) ? (
        <KeepOnPhone onKeep={() => void keep()} failed={phone.failed} />
      ) : save.error ? (
        <RefusalNotice error={save.error} onBill={asBill} />
      ) : null}
      <Button
        block
        size="lg"
        disabled={!valid || save.isPending}
        loading={save.isPending}
        onPress={() => save.mutate()}
      >
        Save expense
      </Button>
      {source.sheet}
    </ScreenShell>
  );
}
