import React, { useCallback, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import { taxV2Api, type MediaObject } from "@finops/api-client";
import {
  Button,
  CardShell,
  ErrorState,
  FormField,
  NText,
  Notice,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { useDocumentSource } from "../../components/document-source";
import { EmployeePicker } from "../../components/employee-picker";
import { ScreenShell } from "../../components/shell";
import { useEntryKey } from "../../lib/attempt-key";
import { uploadDocument, type PickedDocument } from "../../lib/documents";
import { recorded, usePrimaryBook } from "../../lib/finance";
import { useIndia } from "../../lib/india-tax";
import {
  extractMediaText,
  moneyOutReads,
  registerClaim,
  submitClaim,
  type ClaimReceiptInput,
} from "../../lib/money-out";
import { claimRefusal } from "../../lib/purchase-facts";
import { stale, workspaceKeys } from "../../lib/query";
import { fillSupplier, receiptFacts } from "../../lib/receipt-facts";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  ClaimLineCard,
  lineAmount,
  newLine,
  type ClaimLine,
} from "./ClaimLineCard";

function today(): string {
  return new Date().toISOString().slice(0, 10);
}

/** screen.expense — "Submit an expense". One register + one submit command;
 * the claim's totals arrive from the server — the screen never sums lines. */
export function ExpenseScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const india = useIndia() === true;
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
  // A receipt may carry our own GSTIN beside the supplier's.
  const registrations = useQuery({
    queryKey: [...workspaceKeys.taxRegistrations(tenant), "active"],
    staleTime: stale.accounts,
    enabled: india,
    queryFn: ({ signal }) => taxV2Api.registrations({}, { signal }),
  });
  const [employeePartyId, setEmployeePartyId] = useState("");
  const [claimReference, setClaimReference] = useState(
    `EXP-${new Date().getFullYear()}-${String(Math.floor(Math.random() * 9000) + 1000)}`,
  );
  const [reportDate, setReportDate] = useState(today());
  const [memo, setMemo] = useState("");
  const nextId = useRef(1);
  const [lines, setLines] = useState<ClaimLine[]>(() => [
    newLine(0, today(), "TRAVEL"),
  ]);
  /** The lines whose GST has been shown as it will be sent. */
  const [shown, setShown] = useState<Record<number, boolean>>({});
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");

  const currency = entity.data?.functional_currency ?? "INR";
  const missing: string[] = [];
  if (!employeePartyId.trim()) missing.push("claimant");
  lines.forEach((line, i) => {
    const parts = [
      line.description.trim() ? null : "description",
      lineAmount(line) ? null : "amount",
    ].filter(Boolean);
    if (parts.length) missing.push(`line ${i + 1} ${parts.join(" and ")}`);
  });
  const canSubmit =
    !!book.data &&
    missing.length === 0 &&
    lines.every((line) => shown[line.id]) &&
    !busy;

  const setLine = (id: number, patch: Partial<ClaimLine>) =>
    setLines((prev) =>
      prev.map((line) => (line.id === id ? { ...line, ...patch } : line)),
    );
  const setLineShown = useCallback(
    (id: number, now: boolean) =>
      setShown((prev) => (prev[id] === now ? prev : { ...prev, [id]: now })),
    [],
  );

  // One upload for each receipt, however often it is read or sent.
  const uploads = useRef(new Map<PickedDocument, Promise<MediaObject>>());
  const upload = (file: PickedDocument): Promise<MediaObject> => {
    const under = uploads.current.get(file);
    if (under) return under;
    const next = uploadDocument(file).catch((error: unknown) => {
      uploads.current.delete(file);
      throw error;
    });
    uploads.current.set(file, next);
    return next;
  };

  const source = useDocumentSource("Receipt");
  const addReceipt = async (id: number) => {
    const receipt = await source.choose();
    if (!receipt) return;
    setLine(id, { receipt, reading: true });
    let read = {};
    try {
      const media = await upload(receipt);
      const { text } = await extractMediaText(media.id);
      read = receiptFacts(text, {
        own: (registrations.data?.registrations ?? []).map(
          (each) => each.registration_number,
        ),
        by: reportDate,
      });
    } catch {
      // Nothing could be read off it: it is still the receipt, and the person
      // types what it says. Sending the claim uploads it if this did not.
    }
    setLines((prev) =>
      prev.map((line) =>
        line.id !== id || line.receipt !== receipt
          ? line
          : {
              ...line,
              reading: false,
              read,
              bought: {
                ...line.bought,
                supplier: fillSupplier(line.bought.supplier!, read, line.read),
              },
            },
      ),
    );
  };

  const receiptOf = async (
    line: ClaimLine,
    index: number,
  ): Promise<ClaimReceiptInput[]> => {
    if (!line.receipt) return [];
    const media = await upload(line.receipt);
    // Only what was on screen: without a tax code its supplier was not.
    const supplier = line.bought.taxCode ? line.bought.supplier : undefined;
    return [
      {
        line_ordinal: index + 1,
        media_object_id: media.id,
        checksum_sha256: media.checksum_sha256,
        receipt_number: supplier?.number.trim() || undefined,
        issued_date: supplier?.date || line.expense_date,
      },
    ];
  };

  const entry = useEntryKey("expense-claim");
  const saved = useRef<{ content: string; claimId: string } | null>(null);
  const submit = async () => {
    if (!book.data) return;
    setBusy(true);
    setProblem("");
    try {
      const receipts = (await Promise.all(lines.map(receiptOf))).flat();
      const spec = {
        employee_party_id: employeePartyId.trim(),
        book_id: book.data,
        claim_reference: claimReference.trim(),
        report_date: reportDate,
        currency,
        memo: memo || null,
        lines: lines.map((line) => ({
          description: line.description,
          expense_date: line.expense_date,
          category: line.category,
          paid_by: line.paid_by,
          amount: line.amount.trim(),
          bought: line.bought,
        })),
        receipts,
      };
      // Registered but not submitted yet: only the second step is left.
      const content = JSON.stringify(spec);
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
      setProblem(
        claimRefusal(reason) ??
          (reason instanceof Error ? reason.message : "It was not submitted."),
      );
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
      {!book.data ? (
        <ErrorState title="No primary book" />
      ) : (
        <>
          <CardShell icon="expenses" title="The claim">
            <FormField label="Claimant">
              <EmployeePicker
                value={employeePartyId}
                onChange={setEmployeePartyId}
              />
            </FormField>
            <FormField label="Claim reference">
              <TextField
                accessibilityLabel="Claim reference"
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
                accessibilityLabel="Memo"
                value={memo}
                placeholder="What is this claim for?"
                onChangeText={setMemo}
              />
            </FormField>
          </CardShell>
          {lines.map((line, index) => (
            <ClaimLineCard
              key={line.id}
              line={line}
              title={`Line ${index + 1}`}
              currency={currency}
              claimantId={employeePartyId.trim()}
              reportDate={reportDate}
              disabled={busy}
              onChange={(patch) => setLine(line.id, patch)}
              onReceipt={() => void addReceipt(line.id)}
              onRemove={
                lines.length > 1
                  ? () =>
                      setLines((prev) =>
                        prev.filter((each) => each.id !== line.id),
                      )
                  : undefined
              }
              onShown={setLineShown}
            />
          ))}
          <Button
            variant="secondary"
            icon="plus"
            block
            disabled={busy}
            onPress={() => {
              const id = nextId.current++;
              setLines((prev) => [...prev, newLine(id, today())]);
            }}
          >
            Add a line
          </Button>
          {problem ? <Notice tone="danger">{problem}</Notice> : null}
          <Button
            block
            size="lg"
            loading={busy}
            disabled={!canSubmit}
            onPress={() => void submit()}
          >
            Submit expense
          </Button>
          {!busy && missing.length > 0 ? (
            <NText variant="caption" color={colors.warningDefault}>
              Still needed: {missing.join("; ")}
            </NText>
          ) : null}
        </>
      )}
      {source.sheet}
    </ScreenShell>
  );
}
