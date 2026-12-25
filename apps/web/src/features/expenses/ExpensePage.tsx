import { useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { List, Upload } from "@finops/ui/icons";

import { Button, ErrorState, FormField, PageHeader, Select, Text, TextField } from "@finops/ui";
import {
  Button as PrimitiveButton,
  Disclosure,
  Field,
  FilePicker,
  InlineError,
} from "@finops/ui/primitives";
import { HeaderAction } from "../../app/HeaderAction";
import { useAttempt } from "../../lib/attempt";
import { accountingApi } from "../../lib/accounting-api";
import { usePrimaryBook } from "../../lib/finance";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { suiteKeys } from "../suite/api";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  moneyOutReads,
  registerClaim,
  submitClaim,
  type ClaimLineInput,
  type ClaimReceiptInput,
} from "../money-out/api";
import { outcomeOf, searchEmployees, type EmployeeOption } from "./api";
import { EmployeePicker } from "./EmployeePicker";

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
  // Who is claiming: asked for, unless the workspace has exactly one employee,
  // in which case the claim is theirs and the field moves behind "More details".
  const employees = useQuery({
    queryKey: [...suiteKeys.root(), "employees", "sole"],
    queryFn: ({ signal }) => searchEmployees("", { signal }),
    staleTime: stale.accounts,
  });
  const soleEmployee = employees.data?.length === 1 ? employees.data[0]! : null;
  const [chosenEmployee, setEmployee] = useState<EmployeeOption | null>(null);
  const employee = chosenEmployee ?? soleEmployee;
  // A claim that registered but did not submit stays a draft: retrying only
  // submits it, so the claim is never registered twice.
  const registeredClaim = useRef<string | null>(null);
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
  const [draftSaved, setDraftSaved] = useState(false);

  const currency = entity.data?.functional_currency ?? "INR";
  const lineComplete = (line: DraftLine) =>
    line.description.trim().length > 0 && line.amount.trim().length > 0;
  const canSubmit = !!book.data && employee !== null && lines.every(lineComplete) && !busy;
  const missing: string[] = [];
  if (!employee) missing.push("claimant");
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

  const uploaded = useRef<{
    file: File;
    media: Awaited<ReturnType<typeof accountingApi.uploadMedia>>;
  } | null>(null);
  const registers = useAttempt("expenses.claim.register");
  const submits = useAttempt("expenses.claim.submit");
  const submit = async () => {
    if (!book.data) return;
    setBusy(true);
    setNotice("");
    try {
      let receipts: ClaimReceiptInput[] = [];
      if (receiptFile) {
        // The same file is uploaded once, so a retry sends the same claim.
        if (uploaded.current?.file !== receiptFile) {
          uploaded.current = {
            file: receiptFile,
            media: await accountingApi.uploadMedia(receiptFile),
          };
        }
        const { media } = uploaded.current;
        receipts = [
          {
            media_object_id: media.id,
            checksum_sha256: media.checksum_sha256,
            issued_date: reportDate,
          },
        ];
      }
      let claimId = registeredClaim.current;
      if (!claimId) {
        const claimLines: ClaimLineInput[] = lines.map((line) => ({
          description: line.description,
          expense_date: line.expense_date,
          category: line.category,
          paid_by: line.paid_by,
          amount: line.amount,
        }));
        const claimInput = {
          employee_party_id: employee!.id,
          book_id: book.data,
          claim_reference: claimReference.trim(),
          report_date: reportDate,
          currency,
          memo: memo || null,
          lines: claimLines,
          receipts,
        };
        const registered = await registers.hold(claimInput, (key) =>
          registerClaim(claimInput, key),
        );
        if (registered.receipt.state !== "SUCCEEDED") {
          throw new Error(
            registered.receipt.error_reason ??
              "The claim wasn't saved. Nothing was recorded, so it is safe to try again.",
          );
        }
        const claim = (registered.receipt.result as { claim?: { claim_id?: string } })?.claim ?? {};
        claimId = claim.claim_id ?? "";
        if (!claimId) throw new Error("The claim was saved without a reference. Reload and check.");
        registeredClaim.current = claimId;
      }
      const registeredId = claimId;
      const submitted = await submits.hold([registeredId, reportDate], (key) =>
        // The default policy set is created on first use.
        submitClaim(registeredId, "default", reportDate, key),
      );
      const outcome = outcomeOf("submit", submitted);
      if (outcome.kind !== "ok") {
        setDraftSaved(true);
        setNotice(outcome.message);
        return;
      }
      navigate(`/app/tools/expense/${claimId}/submitted`);
    } catch (reason) {
      setNotice(queryError(reason));
    } finally {
      setBusy(false);
    }
  };

  const claimantField = (
    <Field label="Claimant" required>
      {(control) => (
        <EmployeePicker
          id={control.id}
          value={employee}
          onChange={setEmployee}
          invalid={control.invalid}
          aria-describedby={control["aria-describedby"]}
        />
      )}
    </Field>
  );

  return (
    <div className="lm-page">
      <PageHeader
        title="Submit an expense"
        actions={
          <HeaderAction
            icon={List}
            label="View claims"
            onClick={() => navigate("/app/tools/expenses")}
          />
        }
      />
      {notice ? (
        <InlineError
          message={draftSaved ? `${notice} The claim was saved as a draft.` : notice}
          action={
            draftSaved ? (
              <PrimitiveButton size="compact" onClick={() => navigate("/app/tools/expenses")}>
                View claims
              </PrimitiveButton>
            ) : undefined
          }
        />
      ) : null}
      {!book.data ? (
        <ErrorState title="No primary book" />
      ) : (
        <div className="flex max-w-reading flex-col gap-6">
          {soleEmployee ? null : claimantField}
          <section aria-label="Lines" className="flex flex-col gap-4">
            {lines.map((line, index) => (
              <div
                key={index}
                role="group"
                aria-label={lines.length > 1 ? `Line ${index + 1}` : "Line"}
                className="lm-form-grid"
              >
                <FormField label="Description" required>
                  <TextField
                    value={line.description}
                    placeholder="Taxi to client site"
                    onChange={(event) => setLine(index, { description: event.target.value })}
                  />
                </FormField>
                <FormField label={`Amount (${currency})`} required>
                  <TextField
                    value={line.amount}
                    inputMode="decimal"
                    placeholder="0.00"
                    onChange={(event) => setLine(index, { amount: event.target.value })}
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
                <FormField label="Date" required>
                  <TextField
                    type="date"
                    value={line.expense_date}
                    onChange={(event) => setLine(index, { expense_date: event.target.value })}
                  />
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
            <div className="flex flex-wrap items-center gap-3">
              <Button
                variant="ghost"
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
              <FilePicker
                label={receiptFile ? "Choose a different receipt" : "Add a receipt"}
                icon={Upload}
                variant="ghost"
                accept="image/*,application/pdf"
                onFiles={(files) => setReceiptFile(files[0] ?? null)}
              />
              {receiptFile ? (
                <Text variant="small" color="secondary">
                  {receiptFile.name}
                </Text>
              ) : null}
            </div>
          </section>
          <Disclosure summary="More details">
            {soleEmployee ? claimantField : null}
            <div className="lm-form-grid">
              <FormField label="Report date" required>
                <TextField
                  type="date"
                  value={reportDate}
                  onChange={(event) => setReportDate(event.target.value)}
                />
              </FormField>
              <FormField label="Claim reference" required>
                <TextField
                  value={claimReference}
                  onChange={(event) => setClaimReference(event.target.value)}
                />
              </FormField>
              <FormField label="Memo">
                <TextField value={memo} onChange={(event) => setMemo(event.target.value)} />
              </FormField>
            </div>
          </Disclosure>
          <div className="lm-sticky-cta">
            <Button onClick={() => void submit()} loading={busy} disabled={!canSubmit}>
              Submit expense
            </Button>
            {!canSubmit && !busy && missing.length > 0 ? (
              <Text variant="caption" color="warning">
                Still needed: {missing.join("; ")}
              </Text>
            ) : null}
          </div>
        </div>
      )}
    </div>
  );
}
