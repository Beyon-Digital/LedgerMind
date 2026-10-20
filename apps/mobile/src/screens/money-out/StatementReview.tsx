import React, { useCallback, useEffect, useRef, useState } from "react";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { useQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import {
  documentSuggestions,
  importReviewedStatement,
  type StatementTransaction,
  type StatementSource,
} from "@finops/api-client";
import {
  Button,
  CardShell,
  FormField,
  Illustration,
  NText,
  NSwitch,
  TextField,
  useTheme,
} from "@finops/ui-native";
import { listCashAccounts } from "../../lib/payments";
import { workspaceKeys } from "../../lib/query";
import { FieldPicker } from "../money/shared";
import { DateField } from "../../components/date-field";

export function StatementReview({
  evidenceId,
  tenant,
  runId,
  fields,
  bookId,
  onSourceRunChange,
}: {
  evidenceId: string;
  tenant?: string;
  runId?: string;
  fields: unknown;
  bookId: string | null;
  onSourceRunChange?: (runId: string | undefined) => void;
}) {
  const storageKey = `lm.statement-review.${tenant ?? "default"}.${evidenceId}`;
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const storageQueue = useRef<Promise<void>>(Promise.resolve());
  const saveReview = useCallback(
    (snapshot: string) => {
      const write = storageQueue.current
        .catch(() => undefined)
        .then(() => AsyncStorage.setItem(storageKey, snapshot));
      storageQueue.current = write;
      return write;
    },
    [storageKey],
  );
  const submitting = useRef(false);
  const [prepared, setPrepared] = useState<StatementSource>();
  const [hydrated, setHydrated] = useState(false);
  const [sourceRun, setSourceRun] = useState(runId);
  useEffect(() => {
    if (hydrated) onSourceRunChange?.(sourceRun);
  }, [hydrated, onSourceRunChange, sourceRun]);
  const router = useRouter();
  const { colors } = useTheme();
  const [rows, setRows] = useState<StatementTransaction[]>([]);
  const [dirty, setDirty] = useState(false);
  const [accountId, setAccountId] = useState("");
  const [reviewed, setReviewed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [importId, setImportId] = useState("");
  const accounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(),
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
    enabled: !!bookId,
  });
  useEffect(() => {
    let cancelled = false;
    void AsyncStorage.getItem(storageKey)
      .then((raw) => {
        if (cancelled || !raw) return;
        try {
          const saved = JSON.parse(raw) as {
            rows?: StatementTransaction[];
            accountId?: string;
            importId?: string;
            runId?: string;
            prepared?: StatementSource;
          };
          if (saved.rows?.length) {
            setRows(saved.rows);
            setDirty(true);
          }
          setAccountId(saved.accountId ?? "");
          setImportId(saved.importId ?? "");
          setSourceRun(saved.runId);
          setPrepared(saved.prepared);
        } catch {
          setError("Saved statement review could not load.");
        }
      })
      .catch(() => {
        if (!cancelled) setError("Saved statement review could not load.");
      })
      .finally(() => {
        if (!cancelled) setHydrated(true);
      });
    return () => {
      cancelled = true;
    };
  }, [storageKey]);
  useEffect(() => {
    if (!dirty && hydrated) {
      setRows(documentSuggestions(fields).statement.transactions);
      setSourceRun(runId);
    }
  }, [fields, dirty, hydrated, runId]);
  useEffect(() => {
    if (!hydrated || !rows.length || busy || submitting.current) return;
    const timer = setTimeout(() => {
      void saveReview(
        JSON.stringify({
          rows,
          accountId,
          importId,
          runId: sourceRun,
          prepared,
        }),
      ).catch(() =>
        setError(
          "This device could not save the statement review. Keep this screen open until you finish.",
        ),
      );
    }, 400);
    saveTimer.current = timer;
    return () => clearTimeout(timer);
  }, [
    hydrated,
    rows,
    accountId,
    importId,
    sourceRun,
    saveReview,
    prepared,
    busy,
  ]);
  const patch = (
    index: number,
    field: keyof StatementTransaction,
    value: string,
  ) => {
    setDirty(true);
    setReviewed(false);
    setRows((prev) =>
      prev.map((row, i) => (i === index ? { ...row, [field]: value } : row)),
    );
  };
  const submit = async () => {
    if (!sourceRun || !bookId || !reviewed || submitting.current) return;
    submitting.current = true;
    if (saveTimer.current) clearTimeout(saveTimer.current);
    setBusy(true);
    setError("");
    try {
      const snapshot = { rows, accountId, importId, runId: sourceRun };
      let savedSource = prepared;
      await saveReview(JSON.stringify({ ...snapshot, prepared: savedSource }));
      const id = await importReviewedStatement({
        evidenceId,
        runId: sourceRun,
        bankAccountId: accountId,
        bookId,
        rows,
        prepared,
        onPrepared: async (source) => {
          savedSource = source;
          await saveReview(
            JSON.stringify({
              rows,
              accountId,
              importId,
              runId: sourceRun,
              prepared: source,
            }),
          );
          setPrepared(source);
        },
      });
      await saveReview(
        JSON.stringify({ ...snapshot, importId: id, prepared: savedSource }),
      );
      setImportId(id);
    } catch (reason) {
      setError(
        reason instanceof Error
          ? reason.message
          : "Import did not finish. Your review is still here.",
      );
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  };
  return (
    <CardShell
      title="Statement transactions"
      subtitle="Check the suggested rows against the original."
    >
      <Illustration name="banking" width={150} />
      {rows.length ? (
        <>
          <NText variant="small" color={colors.textSecondary}>
            Negative amounts mean money out; positive amounts mean money in.
          </NText>
          {rows.map((row, index) => (
            <CardShell
              key={index}
              title={`Transaction ${index + 1}${row.source_page ? ` · page ${row.source_page}` : ""}`}
            >
              <FormField label="Date">
                <DateField
                  disabled={busy || !!importId}
                  value={row.date}
                  onChange={(value) => patch(index, "date", value)}
                />
              </FormField>
              <FormField label="Signed amount">
                <TextField
                  editable={!busy && !importId}
                  accessibilityLabel={`Transaction ${index + 1} amount`}
                  value={row.amount}
                  keyboardType="numbers-and-punctuation"
                  onChangeText={(value) => patch(index, "amount", value)}
                />
              </FormField>
              <FormField label="Currency">
                <TextField
                  editable={!busy && !importId}
                  value={row.currency}
                  maxLength={3}
                  autoCapitalize="characters"
                  onChangeText={(value) =>
                    patch(index, "currency", value.toUpperCase())
                  }
                />
              </FormField>
              <FormField label="Reference">
                <TextField
                  editable={!busy && !importId}
                  value={row.reference}
                  onChangeText={(value) => patch(index, "reference", value)}
                />
              </FormField>
              <FormField label="Description">
                <TextField
                  editable={!busy && !importId}
                  value={row.description}
                  onChangeText={(value) => patch(index, "description", value)}
                />
              </FormField>
            </CardShell>
          ))}
          <FormField label="Import to bank account">
            <FieldPicker
              disabled={busy || !!importId}
              value={accountId}
              placeholder="Choose a bank account"
              options={(accounts.data ?? [])
                .filter((a) => a.bank_account_id)
                .map((a) => ({
                  value: a.bank_account_id!,
                  label: `${a.cash_key} · ${a.currency}`,
                }))}
              onChange={(value) => {
                if (busy || importId) return;
                setAccountId(value);
                setReviewed(false);
              }}
            />
          </FormField>
          {accounts.error ? (
            <Button variant="secondary" onPress={() => void accounts.refetch()}>
              Retry bank accounts
            </Button>
          ) : null}
          <FormField label="I checked these rows, their signs, and the destination account">
            <NSwitch
              value={reviewed}
              onValueChange={(value) => {
                if (!busy && !importId) {
                  setReviewed(value);
                  setDirty(true);
                }
              }}
            />
          </FormField>
          {error ? <NText accessibilityRole="alert">{error}</NText> : null}
          {importId ? (
            <>
              <NText accessibilityLiveRegion="polite">
                Transactions imported. Match them in Banking; no journal entries
                were posted.
              </NText>
              <Button
                onPress={() =>
                  router.push(`/money/bank?import=${importId}` as never)
                }
              >
                Open Banking
              </Button>
            </>
          ) : (
            <Button
              loading={busy}
              disabled={
                !reviewed || !accountId || !bookId || !sourceRun || busy
              }
              onPress={() => void submit()}
            >
              Import reviewed transactions
            </Button>
          )}
        </>
      ) : (
        <NText variant="small" color={colors.textSecondary}>
          No transaction suggestions yet. Extract with configured AI, or import
          a CSV/OFX in Banking. This statement will not create a supplier bill.
        </NText>
      )}
    </CardShell>
  );
}
