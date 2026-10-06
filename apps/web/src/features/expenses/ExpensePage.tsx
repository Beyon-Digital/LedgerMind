import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";

import {
  Button,
  CardShell,
  ErrorState,
  FormField,
  PageHeader,
  Select,
  Surface,
  Text,
  TextField,
} from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { usePrimaryBook } from "../../lib/finance";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  moneyOutReads,
  registerClaim,
  submissionKey,
  submitClaim,
  type ClaimLineInput,
  type ClaimReceiptInput,
} from "../money-out/api";

const CATEGORIES = [
  { value: "TRAVEL", label: "Travel" },
  { value: "MEALS", label: "Meals" },
  { value: "SUPPLIES", label: "Supplies" },
  { value: "SOFTWARE", label: "Software" },
  { value: "OTHER", label: "Other" },
];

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

/** screen.expense — "Submit an expense" (workspace layout; phone =
 * single-column sticky action). One register + one submit command; the
 * screen never sums lines — totals arrive on the returned claim. */
export function ExpensePage(): React.JSX.Element {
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
  // Contract gap: no v2 read lists PAYEE-role parties (the employee
  // directory). Until one ships, the claimant field is a free-text party id —
  // the backend validates the PAYEE role on register.
  const [employeePartyId, setEmployeePartyId] = useState("");
  const [claimReference, setClaimReference] = useState(
    `EXP-${new Date().getFullYear()}-${String(Math.floor(Math.random() * 9000) + 1000)}`,
  );
  const [reportDate, setReportDate] = useState(today());
  const [memo, setMemo] = useState("");
  const [lines, setLines] = useState<DraftLine[]>([
    { description: "", expense_date: today(), category: "TRAVEL", paid_by: "PERSONAL", amount: "" },
  ]);
  const [receiptFile, setReceiptFile] = useState<File | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");

  const currency = entity.data?.functional_currency ?? "INR";
  const lineComplete = (line: DraftLine) =>
    line.description.trim().length > 0 && line.amount.trim().length > 0;
  const canSubmit =
    !!book.data && employeePartyId.trim().length > 0 && lines.every(lineComplete) && !busy;
  const missing: string[] = [];
  if (!employeePartyId.trim()) missing.push("claimant party id");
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
    setLines((prev) => prev.map((line, i) => (i === index ? { ...line, ...patch } : line)));

  const submit = async () => {
    if (!book.data) return;
    setBusy(true);
    setNotice("");
    try {
      let receipts: ClaimReceiptInput[] = [];
      if (receiptFile) {
        const media = await accountingApi.uploadMedia(receiptFile);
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
      const registered = await registerClaim(
        {
          employee_party_id: employeePartyId.trim(),
          book_id: book.data,
          claim_reference: claimReference.trim(),
          report_date: reportDate,
          currency,
          memo: memo || null,
          lines: claimLines,
          receipts,
        },
        submissionKey("expenses.claim.register", { ref: claimReference }),
      );
      const claim = (registered.receipt.result as { claim?: { claim_id?: string } })?.claim ?? {};
      const claimId = claim.claim_id ?? "";
      if (!claimId) throw new Error("Claim registered without an id");
      await submitClaim(
        claimId,
        policy.data?.name ?? "DEFAULT",
        reportDate,
        submissionKey("expenses.claim.submit", { claimId }),
      );
      navigate(`/app/tools/expense/${claimId}/submitted`);
    } catch (reason) {
      setNotice(queryError(reason));
    } finally {
      setBusy(false);
    }
  };

  const currencyLabel = useMemo(() => `Amounts in ${currency}`, [currency]);

  return (
    <div className="lm-page">
      <PageHeader
        title="Submit an expense"
        subtitle="One claim, checked by policy before it posts — approval is not settlement."
      />
      {notice ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12 }} role="alert">
          <Text variant="small" color="primary">
            {notice}
          </Text>
        </Surface>
      ) : null}
      {!book.data ? (
        <ErrorState
          title="No primary book"
          body="This workspace has no accounting book bound yet — expenses can't be recorded until provisioning finishes."
        />
      ) : (
        <div className="lm-grid-2">
          <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
            <CardShell title="The claim" subtitle={currencyLabel}>
              <div className="lm-form-grid">
                <FormField
                  label="Claimant"
                  hint="The employee's party id — the directory read is a pending contract gap"
                  required
                >
                  <TextField
                    value={employeePartyId}
                    placeholder="Party id of the employee (PAYEE role)"
                    onChange={(event) => setEmployeePartyId(event.target.value)}
                  />
                </FormField>
                <FormField label="Claim reference" required>
                  <TextField
                    value={claimReference}
                    onChange={(event) => setClaimReference(event.target.value)}
                  />
                </FormField>
                <FormField label="Report date" required>
                  <TextField
                    type="date"
                    value={reportDate}
                    onChange={(event) => setReportDate(event.target.value)}
                  />
                </FormField>
                <FormField label="Memo">
                  <TextField
                    value={memo}
                    placeholder="What is this claim for?"
                    onChange={(event) => setMemo(event.target.value)}
                  />
                </FormField>
              </div>
            </CardShell>
            <CardShell title="Lines" subtitle="Each line posts exactly what you enter">
              {lines.map((line, index) => (
                <div key={index} className="lm-form-grid" style={{ marginBottom: 12 }}>
                  <FormField label="Description" required>
                    <TextField
                      value={line.description}
                      placeholder="Taxi to client site"
                      onChange={(event) => setLine(index, { description: event.target.value })}
                    />
                  </FormField>
                  <FormField label="Date" required>
                    <TextField
                      type="date"
                      value={line.expense_date}
                      onChange={(event) => setLine(index, { expense_date: event.target.value })}
                    />
                  </FormField>
                  <FormField label="Category" required>
                    <Select
                      value={line.category}
                      onChange={(event) => setLine(index, { category: event.target.value })}
                    >
                      {CATEGORIES.map((category) => (
                        <option key={category.value} value={category.value}>
                          {category.label}
                        </option>
                      ))}
                    </Select>
                  </FormField>
                  <FormField label="Paid by" required>
                    <Select
                      value={line.paid_by}
                      onChange={(event) =>
                        setLine(index, {
                          paid_by: event.target.value as DraftLine["paid_by"],
                        })
                      }
                    >
                      <option value="PERSONAL">Personal (reimbursable)</option>
                      <option value="COMPANY_CARD">Company card</option>
                    </Select>
                  </FormField>
                  <FormField label={`Amount (${currency})`} required>
                    <TextField
                      value={line.amount}
                      inputMode="decimal"
                      placeholder="0.00"
                      onChange={(event) => setLine(index, { amount: event.target.value })}
                    />
                  </FormField>
                  {lines.length > 1 ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => setLines((prev) => prev.filter((_, i) => i !== index))}
                    >
                      Remove line
                    </Button>
                  ) : null}
                </div>
              ))}
              <Button
                variant="secondary"
                icon="plus"
                onClick={() =>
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
              >
                Add a line
              </Button>
            </CardShell>
          </div>
          <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
            <CardShell title="Receipt" subtitle="Optional — attaches the upload to the claim">
              <input
                type="file"
                accept="image/*,application/pdf"
                onChange={(event) => setReceiptFile(event.target.files?.[0] ?? null)}
              />
              {receiptFile ? (
                <Text variant="caption" color="tertiary">
                  {receiptFile.name} · {receiptFile.size} bytes
                </Text>
              ) : null}
            </CardShell>
            <CardShell title="Review" subtitle={`Recording to book ${book.data.slice(0, 8)}…`}>
              <div className="lm-form">
                <Text variant="small" color="secondary">
                  The claim registers as a draft, then submits for policy check — nothing posts to
                  the books here.
                </Text>
                <div className="lm-sticky-cta">
                  <Button onClick={() => void submit()} loading={busy} disabled={!canSubmit}>
                    Submit expense
                  </Button>
                  {!canSubmit && !busy && missing.length > 0 ? (
                    <Text variant="caption" color="warning">
                      Still needed: {missing.join("; ")}
                    </Text>
                  ) : null}
                  <Text variant="caption" color="tertiary">
                    Entity {entity.data?.display_name ?? "…"} · policy{" "}
                    {policy.data?.name ?? "DEFAULT"} checks the claim on submit
                  </Text>
                </div>
              </div>
            </CardShell>
          </div>
        </div>
      )}
    </div>
  );
}
