import React, { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";

import {
  Button,
  CardShell,
  ErrorState,
  FormField,
  NText,
  Segmented,
  Surface,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { EmployeePicker } from "../../components/employee-picker";
import { uploadDocument } from "../../lib/documents";
import { useDocumentSource } from "../../components/document-source";
import { usePrimaryBook } from "../../lib/finance";
import {
  moneyOutReads,
  registerClaim,
  submitClaim,
  type ClaimLineInput,
  type ClaimReceiptInput,
} from "../../lib/money-out";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { expenseCategoryIcon } from "../../lib/row-icons";
import { useEntryKey } from "../../lib/attempt-key";
import { recorded } from "../../lib/finance";
import { useGstRegistered } from "../../lib/india-tax";

const CATEGORIES = ["TRAVEL", "MEALS", "SUPPLIES", "SOFTWARE", "OTHER"];

interface DraftLine {
  description: string;
  expense_date: string;
  category: string;
  paid_by: "PERSONAL" | "COMPANY_CARD";
  amount: string;
}

function today(): string {
  return new Date().toISOString().slice(0, 10);
}

/** screen.expense — "Submit an expense". One register + one submit command;
 * the claim's totals arrive from the server — the screen never sums lines. */
export function ExpenseScreen(): React.JSX.Element {
  const gst = useGstRegistered();
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const entity = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "entity"],
    queryFn: () => moneyOutReads.entityProfile(),
    staleTime: stale.accounts,
  });
  const policy = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "expense-policy"],
    queryFn: () => moneyOutReads.activePolicyProfile(),
    staleTime: stale.accounts,
    retry: false,
  });
  const [employeePartyId, setEmployeePartyId] = useState("");
  const [claimReference, setClaimReference] = useState(
    `EXP-${new Date().getFullYear()}-${String(Math.floor(Math.random() * 9000) + 1000)}`,
  );
  const [reportDate, setReportDate] = useState(today());
  const [memo, setMemo] = useState("");
  const [lines, setLines] = useState<DraftLine[]>([
    {
      description: "",
      expense_date: today(),
      category: "TRAVEL",
      paid_by: "PERSONAL",
      amount: "",
    },
  ]);
  const [receiptName, setReceiptName] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const pickedRef = React.useRef<{
    uri: string;
    name: string;
    mimeType?: string;
  } | null>(null);

  const currency = entity.data?.functional_currency ?? "INR";
  const lineComplete = (line: DraftLine) =>
    line.description.trim().length > 0 && line.amount.trim().length > 0;
  const canSubmit =
    !!book.data &&
    employeePartyId.trim().length > 0 &&
    lines.every(lineComplete) &&
    !busy;
  const missing: string[] = [];
  if (!employeePartyId.trim()) missing.push("claimant");
  lines.forEach((line, i) => {
    if (!lineComplete(line)) {
      const parts = [
        !line.description.trim() ? "description" : null,
        !line.amount.trim() ? "amount" : null,
      ].filter(Boolean);
      missing.push(`line ${i + 1} ${parts.join(" and ")}`);
    }
  });

  const setLine = (index: number, patch: Partial<DraftLine>) =>
    setLines((prev) =>
      prev.map((line, i) => (i === index ? { ...line, ...patch } : line)),
    );

  const source = useDocumentSource("Receipt");
  const attachReceipt = async () => {
    const picked = await source.choose();
    if (!picked) return;
    pickedRef.current = picked;
    setReceiptName(picked.name);
  };

  const entry = useEntryKey("expense-claim");
  const saved = React.useRef<{ content: string; claimId: string } | null>(null);
  const submit = async () => {
    if (!book.data) return;
    setBusy(true);
    setNotice("");
    try {
      let receipts: ClaimReceiptInput[] = [];
      if (pickedRef.current) {
        const media = await uploadDocument(pickedRef.current);
        receipts = [
          {
            media_object_id: media.id,
            checksum_sha256: media.checksum_sha256,
            issued_date: reportDate,
          },
        ];
      }
      const claimLines: ClaimLineInput[] = lines.map((line) => ({
        description: line.description,
        expense_date: line.expense_date,
        category: line.category,
        paid_by: line.paid_by,
        amount: line.amount,
      }));
      const spec = {
        employee_party_id: employeePartyId.trim(),
        book_id: book.data,
        claim_reference: claimReference.trim(),
        report_date: reportDate,
        currency,
        memo: memo || null,
        lines: claimLines,
        receipts,
      };
      // Registered but not submitted yet: only the second step is left.
      const content = JSON.stringify({ ...spec, receipts: receiptName });
      if (saved.current?.content !== content) {
        const registered = recorded(
          await registerClaim(spec, entry.key("register")),
        );
        entry.settle(undefined, "register");
        const claimId = (
          registered.receipt.result as { claim?: { claim_id?: string } } | null
        )?.claim?.claim_id;
        if (!claimId)
          throw new Error("The claim was saved. Find it in Expenses.");
        saved.current = { content, claimId };
      }
      const { claimId } = saved.current!;
      recorded(
        await submitClaim(
          claimId,
          policy.data?.name ?? "DEFAULT",
          reportDate,
          entry.key("submit"),
        ),
      );
      entry.settle(undefined, "submit");
      saved.current = null;
      router.replace(`/tools/expense/${claimId}/submitted` as never);
    } catch (reason) {
      entry.settle(reason, "register");
      entry.settle(reason, "submit");
      setNotice(reason instanceof Error ? reason.message : "Submit failed.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <ScreenShell
      route="/tools/expense"
      title="Expenses"
      headerAction={{
        icon: "plus",
        label: "Record a paid expense",
        onPress: () => router.push("/purchases/expenses/new" as never),
      }}
    >
      {notice ? (
        <Surface tone="secondary" bordered={false} style={{ padding: 12 }}>
          <NText variant="small" color={colors.textPrimary}>
            {notice}
          </NText>
        </Surface>
      ) : null}
      {!book.data ? (
        <ErrorState
          title="No primary book"
          body="This workspace has no accounting book bound yet — expenses can't be recorded until provisioning finishes."
        />
      ) : (
        <>
          <CardShell
            icon="expenses"
            title="The claim"
            subtitle={`Amounts in ${currency}`}
          >
            <FormField label="Claimant">
              <EmployeePicker
                value={employeePartyId}
                onChange={setEmployeePartyId}
              />
            </FormField>
            <FormField label="Claim reference">
              <TextField
                value={claimReference}
                onChangeText={setClaimReference}
              />
            </FormField>
            <FormField label="Report date">
              <DateField
                label="Report date"
                value={reportDate}
                onChange={setReportDate}
              />
            </FormField>
            <FormField label="Memo">
              <TextField
                value={memo}
                placeholder="What is this claim for?"
                onChangeText={setMemo}
              />
            </FormField>
          </CardShell>
          {lines.map((line, index) => (
            <CardShell icon="receipt" key={index} title={`Line ${index + 1}`}>
              <FormField label="Description">
                <TextField
                  value={line.description}
                  placeholder="Taxi to client site"
                  onChangeText={(text) => setLine(index, { description: text })}
                />
              </FormField>
              <FormField label="Date">
                <DateField
                  label={`Date line ${index + 1}`}
                  value={line.expense_date}
                  onChange={(expense_date) => setLine(index, { expense_date })}
                />
              </FormField>
              <FormField label="Category">
                <Segmented
                  options={CATEGORIES.map((category) => ({
                    value: category,
                    label: category.charAt(0) + category.slice(1).toLowerCase(),
                    icon: expenseCategoryIcon(category),
                  }))}
                  value={line.category}
                  onChange={(value) => setLine(index, { category: value })}
                />
              </FormField>
              <FormField label="Paid by">
                <Segmented
                  options={[
                    { value: "PERSONAL", label: "Personal", icon: "wallet" },
                    {
                      value: "COMPANY_CARD",
                      label: "Company card",
                      icon: "payments",
                    },
                  ]}
                  value={line.paid_by}
                  onChange={(value) =>
                    setLine(index, { paid_by: value as DraftLine["paid_by"] })
                  }
                />
              </FormField>
              <FormField label={`Amount (${currency})`}>
                <TextField
                  value={line.amount}
                  placeholder="0.00"
                  keyboardType="decimal-pad"
                  onChangeText={(text) => setLine(index, { amount: text })}
                />
              </FormField>
              {lines.length > 1 ? (
                <Button
                  variant="ghost"
                  size="sm"
                  onPress={() =>
                    setLines((prev) => prev.filter((_, i) => i !== index))
                  }
                >
                  Remove line
                </Button>
              ) : null}
            </CardShell>
          ))}
          <Button
            variant="secondary"
            icon="plus"
            onPress={() =>
              setLines((prev) => [
                ...prev,
                {
                  description: "",
                  expense_date: today(),
                  category: "OTHER",
                  paid_by: "PERSONAL",
                  amount: "",
                },
              ])
            }
            block
          >
            Add a line
          </Button>
          <CardShell
            icon="attachment"
            title="Receipt"
            subtitle="Optional — attaches the upload to the claim"
          >
            <Button
              variant="secondary"
              icon="upload"
              onPress={() => void attachReceipt()}
              block
            >
              {receiptName || "Pick a receipt"}
            </Button>
          </CardShell>
          <CardShell
            icon="check"
            title="Review"
            subtitle={`Recording to book ${book.data.slice(0, 8)}…`}
          >
            <NText variant="small" color={colors.textSecondary}>
              The claim registers as a draft, then submits for policy check —
              nothing posts to the books here.
            </NText>
            {gst ? (
              <NText variant="small" color={colors.warningDefault}>
                GST not claimed: posted to cost. A claim has no tax lines.
              </NText>
            ) : null}
            <Button
              onPress={() => void submit()}
              loading={busy}
              disabled={!canSubmit}
              block
            >
              Submit expense
            </Button>
            {!canSubmit && !busy && missing.length > 0 ? (
              <NText variant="caption" color={colors.warningDefault}>
                Still needed: {missing.join("; ")}
              </NText>
            ) : null}
            <NText variant="caption" color={colors.textTertiary}>
              Entity {entity.data?.display_name ?? "…"} · policy{" "}
              {policy.data?.name ?? "DEFAULT"} checks the claim on submit
            </NText>
          </CardShell>
        </>
      )}
      {source.sheet}
    </ScreenShell>
  );
}
