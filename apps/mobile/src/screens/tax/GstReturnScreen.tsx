//! A month's GST working papers, a question at a time: the month and the
//! business, what was sold and bought, the match with GSTR-2B, the totals and
//! what is shared. Each document opens as its own short wizard. These are
//! papers for a review: nothing here is filed or posted.

import React, { useEffect, useRef, useState } from "react";
import { Alert, View } from "react-native";
import { useRouter } from "expo-router";
import * as FileSystem from "expo-file-system/legacy";
import * as Sharing from "expo-sharing";
import { useQuery } from "@tanstack/react-query";
import {
  blankGstAdvance,
  blankGstDraft,
  blankGstRecord,
  gstApi,
  gstReviewPackage,
  parseGstRecords,
  parseGstr2b,
  gstr2bExpectedDate,
  gstSectionsCsv,
  indiaToday,
  type GstAdvance,
  type GstDraft,
  type GstDraftInput,
  type GstRecord,
} from "@finops/api-client";
import {
  Button,
  Card,
  Checkbox,
  EmptyState,
  ErrorState,
  FormField,
  ListRow,
  NText,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import { ScreenShell } from "../../components/shell";
import { RecordSkeleton } from "../../components/skeletons";
import { Wizard, type WizardStep } from "../../components/wizard";
import { answered, attemptKey } from "../../lib/attempt-key";
import { pickDocument, uploadDocument } from "../../lib/documents";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { GstAdvanceWizard } from "./GstAdvanceWizard";
import { GstRecordWizard, amountWords } from "./GstRecordWizard";
import { GstTotals } from "./GstTotals";
import { StatementReviewNative } from "./StatementReviewNative";
import { KIND_NAMES, monthTitle, recentMonths } from "./gst-words";
import { useGstIdentity } from "./use-gst-identity";

/** The most documents and advances one month's papers hold. */
const MOST = 100;
const FULL = `One month holds ${MOST} documents and advances.`;

export function GstReturnScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [period, setPeriod] = useState(() => indiaToday().slice(0, 7));
  return (
    <Editor
      key={`${tenant}:${period}`}
      tenant={tenant}
      period={period}
      onPeriod={setPeriod}
    />
  );
}

/** What is open over the papers. `made`: only just added, so it can go. */
type Open =
  | { kind: "record"; index: number; made: boolean }
  | { kind: "advance"; index: number; made: boolean }
  | { kind: "payments" }
  | null;

function Editor({
  tenant,
  period,
  onPeriod,
}: {
  tenant: string;
  period: string;
  onPeriod: (period: string) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const query = useQuery({
    queryKey: ["lm", tenant, "gst-draft", period],
    queryFn: ({ signal }) => gstApi.draft(period, { signal }),
  });
  const known = useGstIdentity();
  const [input, setInput] = useState<GstDraftInput>(() =>
    blankGstDraft(period),
  );
  const records = input.records;
  const advances = input.advances ?? [];
  const full = records.length + advances.length >= MOST;
  const [saved, setSaved] = useState<GstDraft | null>(null);
  const [dirty, setDirty] = useState(false);
  const [step, setStep] = useState("month");
  const [open, setOpen] = useState<Open>(null);
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const pending = useRef<{ input: GstDraftInput; key: string } | null>(null);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  useEffect(() => {
    if (query.data && !dirty) {
      setInput({ ...query.data.input, expected_version: query.data.version });
      setSaved(query.data);
    }
  }, [query.data, dirty]);
  // A month with no papers yet starts with what the books already know. It is
  // not an edit: nothing is lost by leaving, and a person still checks it.
  const start = query.data === null && !dirty;
  useEffect(() => {
    if (!start) return;
    setInput((old) => ({
      ...old,
      business_name: old.business_name || known.name,
      gstin: old.gstin || known.gstin,
    }));
  }, [start, known.name, known.gstin]);

  function edit(patch: Partial<GstDraftInput>) {
    setInput((v) => ({ ...v, ...patch }));
    setDirty(true);
    setError("");
    pending.current = null;
  }
  /** True when it went through; otherwise `error` says why not. */
  async function run(fn: () => Promise<void>): Promise<boolean> {
    setBusy(true);
    setError("");
    try {
      await fn();
      return true;
    } catch (e) {
      if (live.current) setError(queryError(e));
      return false;
    } finally {
      if (live.current) setBusy(false);
    }
  }
  async function save() {
    pending.current ??= {
      input: JSON.parse(JSON.stringify(input)) as GstDraftInput,
      key: attemptKey("gst-draft"),
    };
    const result = await gstApi
      .save(pending.current.input, pending.current.key)
      .catch((error: unknown) => {
        // A refusal is final for its key; a lost answer goes again with it.
        if (answered(error)) pending.current = null;
        throw error;
      });
    if (result.receipt.state !== "SUCCEEDED") {
      pending.current = null;
      throw new Error(
        "Draft was not saved. Check access and reload the latest revision.",
      );
    }
    const draft = await gstApi.draft(period);
    if (!draft)
      throw new Error(
        "Saved revision could not be loaded. Retry to recover it.",
      );
    if (live.current) {
      setInput({ ...draft.input, expected_version: draft.version });
      setSaved(draft);
      setDirty(false);
      pending.current = null;
    }
  }
  async function import2b() {
    const file = await pickDocument();
    if (!file || !live.current) return;
    const info = await FileSystem.getInfoAsync(file.uri);
    if (!info.exists || (info.size ?? 0) > 1_000_000)
      throw new Error("Choose GSTR-2B JSON under 1 MB.");
    const parsed = parseGstr2b(
      await FileSystem.readAsStringAsync(file.uri),
      `file:${file.name}`,
    );
    if (!live.current) return;
    if (
      parsed.statement.period !== period ||
      parsed.statement.gstin !== input.gstin
    )
      throw new Error("GSTR-2B must match this month and GSTIN.");
    const media = await uploadDocument(file);
    if (live.current) {
      edit({
        gstr2b: {
          ...parsed.statement,
          source_ref: `media:${media.id}`,
          records: parsed.statement.records.map((record) => ({
            ...record,
            source_ref: `media:${media.id}`,
          })),
        },
      });
      setError(parsed.warnings.join(" "));
    }
  }
  async function shareOffline(file: { filename: string; csv: string }) {
    const name = file.filename
      .replace(/[^a-z0-9_.-]/gi, "_")
      .replaceAll("..", "_");
    const path = FileSystem.cacheDirectory + `GST-${period}-${name}`;
    await FileSystem.writeAsStringAsync(path, file.csv);
    await Sharing.shareAsync(path, {
      mimeType: "text/csv",
      UTI: "public.comma-separated-values-text",
    });
  }
  async function shareSections() {
    if (!saved || dirty) return;
    const path =
      FileSystem.cacheDirectory +
      `GST-${period}-sections-r${saved.version}.csv`;
    await FileSystem.writeAsStringAsync(path, gstSectionsCsv(saved));
    await Sharing.shareAsync(path, {
      mimeType: "text/csv",
      UTI: "public.comma-separated-values-text",
    });
  }
  async function addFile() {
    const file = await pickDocument();
    if (!file || !live.current) return;
    if (full) throw new Error(FULL);
    if (file.name.toLowerCase().endsWith(".json")) {
      const info = await FileSystem.getInfoAsync(file.uri);
      if (!info.exists || (info.size ?? 0) > 65536)
        throw new Error("Choose a JSON register under 64 KB.");
      const read = parseGstRecords(
        await FileSystem.readAsStringAsync(file.uri),
      );
      if (read.length + records.length + advances.length > MOST)
        throw new Error(FULL);
      if (live.current) edit({ records: [...records, ...read] });
      return;
    }
    const object = await uploadDocument(file);
    if (!live.current) return;
    edit({
      records: [
        ...records,
        { ...blankGstRecord(), source_ref: `media:${object.id}` },
      ],
    });
    setOpen({ kind: "record", index: records.length, made: true });
  }
  function addRecord() {
    setAdding(false);
    edit({ records: [...records, blankGstRecord()] });
    setOpen({ kind: "record", index: records.length, made: true });
  }
  function addAdvance() {
    setAdding(false);
    edit({ advances: [...advances, blankGstAdvance()], sales_complete: false });
    setOpen({ kind: "advance", index: advances.length, made: true });
  }
  const putRecords = (next: GstRecord[]) => {
    edit({ records: next });
    setOpen(null);
  };
  const putAdvances = (next: GstAdvance[]) => {
    edit({ advances: next, sales_complete: false });
    setOpen(null);
  };

  function leave() {
    Alert.alert("Save these papers?", undefined, [
      { text: "Keep editing", style: "cancel" },
      { text: "Don’t save", style: "destructive", onPress: router.back },
      {
        text: "Save",
        onPress: () =>
          void run(save).then((done) => {
            if (done) router.back();
          }),
      },
    ]);
  }
  async function share() {
    if (!saved || dirty) return;
    if (!(await Sharing.isAvailableAsync()))
      throw new Error("Sharing is unavailable on this device.");
    const path = `${FileSystem.cacheDirectory}GST-${period}-draft-r${saved.version}.json`;
    await FileSystem.writeAsStringAsync(path, gstReviewPackage(saved));
    await Sharing.shareAsync(path, { mimeType: "application/json" });
  }

  if (query.isPending || query.error)
    return (
      <ScreenShell title="Prepare GST">
        {query.error ? (
          <ErrorState
            title="Couldn’t load this month"
            body={queryError(query.error)}
            onRetry={() => void query.refetch()}
          />
        ) : (
          <RecordSkeleton label="Loading your GST papers" />
        )}
      </ScreenShell>
    );

  if (open?.kind === "payments")
    return (
      <StatementReviewNative
        records={records}
        onBusyChange={setBusy}
        onExit={() => setOpen(null)}
      />
    );
  const record = open?.kind === "record" ? records[open.index] : undefined;
  if (open?.kind === "record" && record) {
    const without = () => records.filter((_, at) => at !== open.index);
    return (
      <GstRecordWizard
        record={record}
        period={period}
        onSave={(next) =>
          putRecords(records.map((r, at) => (at === open.index ? next : r)))
        }
        onRemove={open.made ? () => putRecords(without()) : undefined}
        onExit={() => {
          // One typed in and left at once was never anything.
          const empty =
            open.made &&
            JSON.stringify(record) === JSON.stringify(blankGstRecord());
          if (empty) putRecords(without());
          else setOpen(null);
        }}
      />
    );
  }
  const advance = open?.kind === "advance" ? advances[open.index] : undefined;
  if (open?.kind === "advance" && advance) {
    const without = () => advances.filter((_, at) => at !== open.index);
    return (
      <GstAdvanceWizard
        advance={advance}
        invoices={records}
        period={period}
        onSave={(next) =>
          putAdvances(advances.map((a, at) => (at === open.index ? next : a)))
        }
        onRemove={open.made ? () => putAdvances(without()) : undefined}
        onExit={() => (open.made ? putAdvances(without()) : setOpen(null))}
      />
    );
  }

  const state = (item: { reviewed: boolean; excluded: boolean }) =>
    item.excluded
      ? ({ label: "Left out", tone: "neutral" } as const)
      : item.reviewed
        ? ({ label: "Checked", tone: "success" } as const)
        : ({ label: "To check", tone: "warning" } as const);
  const statement = input.gstr2b;
  const months = recentMonths(indiaToday());
  const offline = saved?.summary.offline_export;

  const steps: WizardStep[] = [
    {
      key: "month",
      title: "Which month?",
      ready: Boolean(input.business_name.trim()),
      content: (
        <View>
          <FormField label="Month">
            <SearchPicker
              label="Month"
              placeholder="Choose a month"
              value={period}
              options={(months.includes(period)
                ? months
                : [period, ...months]
              ).map((month) => ({ value: month, label: monthTitle(month) }))}
              onChange={(next) => {
                if (next === period) return;
                if (!dirty) return onPeriod(next);
                void run(save).then((done) => {
                  if (done) onPeriod(next);
                });
              }}
              disabled={busy}
            />
          </FormField>
          <FormField label="Business name">
            <TextField
              accessibilityLabel="Business name"
              editable={!busy}
              value={input.business_name}
              onChangeText={(business_name) => edit({ business_name })}
            />
          </FormField>
          <FormField label="GSTIN">
            <TextField
              accessibilityLabel="GSTIN"
              editable={!busy}
              value={input.gstin}
              autoCapitalize="characters"
              autoCorrect={false}
              maxLength={15}
              onChangeText={(gstin) =>
                edit({
                  gstin: gstin.toUpperCase(),
                  registration_confirmed: false,
                })
              }
            />
          </FormField>
          <Checkbox
            disabled={busy}
            checked={input.registration_confirmed}
            onCheckedChange={(registration_confirmed) =>
              edit({ registration_confirmed })
            }
            label="I checked this GSTIN"
          />
        </View>
      ),
    },
    {
      key: "records",
      title: "What did you sell and buy?",
      content: (
        <>
          {records.length + advances.length === 0 ? (
            <EmptyState
              icon="receipt"
              title="Nothing added yet"
              action={
                <Button
                  variant="secondary"
                  icon="plus"
                  disabled={busy}
                  onPress={() => setAdding(true)}
                >
                  Add
                </Button>
              }
            />
          ) : (
            <>
              <Card style={{ paddingVertical: 4 }}>
                {records.map((r, index) => (
                  <ListRow
                    key={`record-${index}`}
                    icon={r.kind.startsWith("SALE") ? "money-in" : "money-out"}
                    title={r.counterparty || KIND_NAMES[r.kind]}
                    subtitle={[
                      r.invoice_number || "No number yet",
                      amountWords(r.taxable_amount, r.currency),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                    status={state(r)}
                    onPress={
                      busy
                        ? undefined
                        : () => setOpen({ kind: "record", index, made: false })
                    }
                  />
                ))}
                {advances.map((a, index) => (
                  <ListRow
                    key={`advance-${index}`}
                    icon="wallet"
                    title={a.counterparty || "Advance"}
                    subtitle={[
                      "Advance",
                      amountWords(a.gross_amount, a.currency),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                    status={state(a)}
                    onPress={
                      busy
                        ? undefined
                        : () => setOpen({ kind: "advance", index, made: false })
                    }
                  />
                ))}
              </Card>
              <Button
                variant="secondary"
                icon="plus"
                disabled={busy || full}
                onPress={() => setAdding(true)}
              >
                Add another
              </Button>
              {full ? (
                <NText variant="small" color={colors.textSecondary}>
                  {FULL}
                </NText>
              ) : null}
            </>
          )}
          <View>
            <Checkbox
              disabled={busy}
              checked={input.sales_complete}
              onCheckedChange={(sales_complete) => edit({ sales_complete })}
              label="All sales and advances are here"
            />
            <Checkbox
              disabled={busy}
              checked={input.purchases_complete}
              onCheckedChange={(purchases_complete) =>
                edit({ purchases_complete })
              }
              label="All purchases are here"
            />
          </View>
        </>
      ),
    },
    {
      key: "match",
      title: "Do your purchases match GSTR-2B?",
      optional: true,
      content: (
        <>
          <ListRow
            icon="document"
            title={
              statement
                ? `${statement.records.length} records in GSTR-2B`
                : "No GSTR-2B yet"
            }
            subtitle={
              statement
                ? undefined
                : `Usually ready on ${shortDate(gstr2bExpectedDate(period))}`
            }
            status={statement ? { label: "Added", tone: "success" } : undefined}
          />
          <Button
            variant="secondary"
            icon="upload"
            disabled={busy}
            onPress={() => void run(import2b)}
          >
            {statement ? "Replace GSTR-2B" : "Add the GSTR-2B file"}
          </Button>
          {statement ? (
            <Checkbox
              disabled={busy || (statement.unsupported_tables?.length ?? 0) > 0}
              checked={Boolean(statement.complete)}
              onCheckedChange={(complete) =>
                edit({ gstr2b: { ...statement, complete } })
              }
              label="Every table that matters is included"
            />
          ) : null}
          <Card style={{ paddingVertical: 4 }}>
            <ListRow
              icon="bank"
              title="Match bank or card payments"
              onPress={busy ? undefined : () => setOpen({ kind: "payments" })}
            />
          </Card>
        </>
      ),
    },
    {
      key: "totals",
      title: "Do these totals look right?",
      content:
        saved && !dirty ? (
          <GstTotals draft={saved} />
        ) : (
          <RecordSkeleton label="Working out the totals" />
        ),
    },
    {
      key: "share",
      title: "Share with your accountant",
      content: (
        <>
          <Card style={{ paddingVertical: 4 }}>
            <ListRow
              icon="documents"
              title="Working papers"
              subtitle="Everything, with open questions"
              onPress={
                busy || !saved || dirty ? undefined : () => void run(share)
              }
            />
            <ListRow
              icon="chart"
              title="Tables"
              subtitle="CSV"
              onPress={
                busy || !saved || dirty
                  ? undefined
                  : () => void run(shareSections)
              }
            />
            {(offline?.files ?? []).map((file) => (
              <ListRow
                key={file.filename}
                icon="file"
                title={`${file.section.toUpperCase()} for the offline tool`}
                subtitle="CSV"
                onPress={
                  busy || dirty
                    ? undefined
                    : () => void run(() => shareOffline(file))
                }
              />
            ))}
          </Card>
          {offline?.blocked.length ? (
            <FormField label="Left out of the offline tool files">
              {offline.blocked.map((row, at) => (
                <NText key={at} variant="small" color={colors.textSecondary}>
                  {`${row.invoice_number ?? row.source_ref}: ${row.reason}`}
                </NText>
              ))}
            </FormField>
          ) : null}
          {offline ? (
            <NText variant="small" color={colors.textTertiary}>
              {offline.instructions}
            </NText>
          ) : null}
        </>
      ),
    },
  ];
  return (
    <>
      <Wizard
        title={monthTitle(period)}
        steps={steps}
        step={step}
        onStep={(next) => {
          setError("");
          setStep(next);
        }}
        // The totals are the server's, so the papers are saved to see them.
        onNext={(from) =>
          from === "match" && (dirty || !saved) ? run(save) : true
        }
        pending={busy}
        error={error || null}
        finish={{ label: "Done", onPress: () => router.back() }}
        onExit={dirty ? leave : undefined}
      />
      <Sheet open={adding} title="Add" onClose={() => setAdding(false)}>
        <ListRow
          icon="upload"
          title="From a file"
          subtitle="A bill, an invoice or a JSON register"
          onPress={() => {
            setAdding(false);
            void run(addFile);
          }}
        />
        <ListRow icon="receipt" title="Type it in" onPress={addRecord} />
        <ListRow
          icon="wallet"
          title="Money received before an invoice"
          onPress={addAdvance}
        />
      </Sheet>
    </>
  );
}
