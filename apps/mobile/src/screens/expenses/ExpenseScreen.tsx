//! An expense claim: who is claiming, a list of what was spent (each line in a
//! sheet of its own), the day it is handed in, then all of it to check.

import React, { useCallback, useRef, useState } from "react";
import { View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import {
  businessToday,
  formatAmount,
  taxV2Api,
  type MediaObject,
} from "@finops/api-client";
import {
  Button,
  Card,
  ErrorState,
  FormField,
  NText,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { useDocumentSource } from "../../components/document-source";
import { EmployeePicker } from "../../components/employee-picker";
import { ScreenShell, type HeaderAction } from "../../components/shell";
import { RecordSkeleton } from "../../components/skeletons";
import { Wizard, WizardReview } from "../../components/wizard";
import { answered, useEntryKey } from "../../lib/attempt-key";
import { uploadDocument, type PickedDocument } from "../../lib/documents";
import { employeeKey, listEmployees } from "../../lib/employees";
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
import { useTaxName } from "../../lib/standard-hooks";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import {
  ClaimLineRow,
  ClaimLineSheet,
  lineAmount,
  lineLacks,
  newLine,
  type ClaimLine,
  type LineCredit,
} from "./ClaimLineCard";

type StepKey = "who" | "spent" | "details" | "check";

/** The step a refusal is about, when it names one. */
const stepOf = (words: string, reason: unknown): StepKey | null =>
  /^Line \d/.test(words)
    ? "spent"
    : reason instanceof Error &&
        /claim_reference|report_date|period_closed/i.test(reason.message)
      ? "details"
      : null;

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
    `EXP-${businessToday().slice(0, 4)}-${String(Math.floor(Math.random() * 9000) + 1000)}`,
  );
  const [reportDate, setReportDate] = useState(businessToday());
  const [memo, setMemo] = useState("");
  const nextId = useRef(0);
  const [lines, setLines] = useState<ClaimLine[]>([]);
  /** The line whose sheet is open. */
  const [open, setOpen] = useState<number | null>(null);
  /** The line just added, until something is said about it. */
  const [untouched, setUntouched] = useState<number | null>(null);
  /** What becomes of each line's GST, once worked out as it will be sent. */
  const [credits, setCredits] = useState<Record<number, LineCredit>>({});
  const [step, setStep] = useState<StepKey>("who");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<{
    words: string;
    unknown: boolean;
  } | null>(null);
  const taxName = useTaxName();
  const people = useQuery({
    queryKey: employeeKey(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listEmployees({ signal }),
  });

  const currency = entity.data?.functional_currency ?? "INR";
  const missing: string[] = [];
  if (!employeePartyId.trim()) missing.push("claimant");
  if (lines.length === 0) missing.push("what was spent");
  lines.forEach((line, i) => {
    const lacks = lineLacks(line, credits[line.id], taxName);
    if (lacks) missing.push(`line ${i + 1} ${lacks}`);
  });
  const linesReady =
    lines.length > 0 &&
    lines.every(
      (line) =>
        line.description.trim() && lineAmount(line) && credits[line.id]?.shown,
    );
  const canSubmit = !!book.data && missing.length === 0 && linesReady && !busy;

  const setLine = (id: number, patch: Partial<ClaimLine>) => {
    setUntouched((prev) => (prev === id ? null : prev));
    setLines((prev) =>
      prev.map((line) => (line.id === id ? { ...line, ...patch } : line)),
    );
  };
  const setCredit = useCallback(
    (id: number, now: LineCredit) =>
      setCredits((prev) =>
        prev[id]?.shown === now.shown &&
        prev[id].pending === now.pending &&
        prev[id].words === now.words
          ? prev
          : { ...prev, [id]: now },
      ),
    [],
  );
  const addLine = () => {
    const id = nextId.current++;
    setLines((prev) => [
      ...prev,
      newLine(id, businessToday(), prev.length === 0 ? "TRAVEL" : undefined),
    ]);
    setUntouched(id);
    setOpen(id);
  };
  const removeLine = (id: number) => {
    setOpen(null);
    setLines((prev) => prev.filter((each) => each.id !== id));
  };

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
    setProblem(null);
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
      const words =
        claimRefusal(reason) ??
        (reason instanceof Error ? reason.message : "It was not submitted.");
      setProblem({ words, unknown: !answered(reason) });
      const about = stepOf(words, reason);
      if (about) setStep(about);
    } finally {
      setBusy(false);
    }
  };

  const headerActions: HeaderAction[] = [
    {
      icon: "plus",
      label: "Record a paid expense",
      onPress: () => router.push("/purchases/expenses/new" as never),
    },
  ];
  if (!book.data)
    return (
      <ScreenShell title="Expenses" headerActions={headerActions}>
        {book.isLoading ? (
          <RecordSkeleton label="Opening the books" />
        ) : (
          <ErrorState title="No primary book" />
        )}
      </ScreenShell>
    );

  const rows = (
    <>
      {lines.length > 0 ? (
        <Card style={{ paddingVertical: 8 }}>
          {lines.map((line, index) => (
            <ClaimLineRow
              key={line.id}
              line={line}
              title={`Line ${index + 1}`}
              currency={currency}
              credit={credits[line.id]}
              lacks={lineLacks(line, credits[line.id], taxName)}
              onPress={() => setOpen(line.id)}
            />
          ))}
        </Card>
      ) : null}
      <Button
        variant="secondary"
        icon="plus"
        block
        disabled={busy}
        onPress={addLine}
      >
        Add an expense
      </Button>
    </>
  );

  return (
    <>
      <Wizard
        title="Expenses"
        headerActions={headerActions}
        step={step}
        onStep={(next) => {
          // What was refused has been read, and may be put right by now.
          setProblem(null);
          setStep(next as StepKey);
        }}
        finish={{ label: "Submit expense", onPress: () => void submit() }}
        pending={busy}
        error={problem?.words}
        errorTone={problem?.unknown ? "warning" : "danger"}
        steps={[
          {
            key: "who",
            title: "Who is claiming?",
            ready: !!employeePartyId.trim(),
            content: (
              <View>
                <FormField label="Claimant">
                  <EmployeePicker
                    value={employeePartyId}
                    onChange={setEmployeePartyId}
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
              </View>
            ),
          },
          {
            key: "spent",
            title: "What was spent?",
            ready: linesReady,
            content: rows,
          },
          {
            key: "details",
            title: "When is it handed in?",
            optional: true,
            content: (
              <View>
                <FormField label="Report date">
                  <DateField
                    label="Report date"
                    value={reportDate}
                    onChange={setReportDate}
                  />
                </FormField>
                <FormField label="Claim reference">
                  <TextField
                    accessibilityLabel="Claim reference"
                    value={claimReference}
                    onChangeText={setClaimReference}
                  />
                </FormField>
              </View>
            ),
          },
          {
            key: "check",
            title: "Is this right?",
            ready: canSubmit,
            content: (
              <>
                <WizardReview
                  onEdit={(next) => setStep(next as StepKey)}
                  disabled={busy}
                  groups={[
                    {
                      step: "who",
                      title: "Claimant",
                      rows: [
                        {
                          label: "Name",
                          value:
                            people.data?.find(
                              (each) => each.party_id === employeePartyId,
                            )?.display_name ??
                            (employeePartyId ? "Chosen" : null),
                        },
                        { label: "Memo", value: memo.trim() },
                      ],
                    },
                    {
                      step: "spent",
                      title: "Spent",
                      rows: lines.map((line, index) => ({
                        label: `${index + 1}. ${line.description.trim()}`,
                        value: [
                          formatAmount(lineAmount(line), currency),
                          credits[line.id]?.words,
                        ]
                          .filter(Boolean)
                          .join("\n"),
                      })),
                    },
                    {
                      step: "details",
                      title: "Handed in",
                      rows: [
                        {
                          label: "Report date",
                          value: reportDate && shortDate(reportDate),
                        },
                        {
                          label: "Claim reference",
                          value: claimReference.trim(),
                        },
                      ],
                    },
                  ]}
                />
                {!busy && missing.length > 0 ? (
                  <NText variant="small" color={colors.warningDefault}>
                    Still needed: {missing.join("; ")}
                  </NText>
                ) : null}
              </>
            ),
          },
        ]}
      />
      {lines.map((line, index) => (
        <ClaimLineSheet
          key={line.id}
          open={open === line.id}
          line={line}
          title={`Line ${index + 1}`}
          currency={currency}
          claimantId={employeePartyId.trim()}
          reportDate={reportDate}
          disabled={busy}
          onChange={(patch) => setLine(line.id, patch)}
          onReceipt={() => void addReceipt(line.id)}
          onRemove={() => removeLine(line.id)}
          onClose={() => {
            // Opened and put away with nothing said: there is no such line.
            if (untouched === line.id) removeLine(line.id);
            else setOpen(null);
          }}
          onCredit={setCredit}
        >
          {/* Where a receipt comes from is asked over the line's own sheet. */}
          {open === line.id ? source.sheet : null}
        </ClaimLineSheet>
      ))}
    </>
  );
}
