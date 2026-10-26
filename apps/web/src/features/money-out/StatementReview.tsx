import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  documentSuggestions,
  importReviewedStatement,
  statementCsv,
  type StatementTransaction,
  type StatementSource,
} from "@finops/api-client";
import { Button, CardShell, FormField, Illustration, Select, Text, TextField } from "@finops/ui";
import { listCashAccounts } from "../payments/paymentsLib";
import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";

export function StatementReview({
  evidenceId,
  tenant,
  runId,
  fields,
  bookId,
  onSourceRunChange,
  source,
}: {
  evidenceId: string;
  tenant?: string;
  runId?: string;
  fields: unknown;
  bookId: string | null;
  onSourceRunChange?: (runId: string | undefined) => void;
  source?: { runId: string; fields: unknown };
}) {
  const storageKey = `lm.statement-review.${tenant ?? "default"}.${evidenceId}`;
  const [saved] = useState(() => {
    try {
      return JSON.parse(localStorage.getItem(storageKey) ?? "null") as {
        rows?: StatementTransaction[];
        accountId?: string;
        importId?: string;
        runId?: string;
        prepared?: StatementSource;
      } | null;
    } catch {
      return null;
    }
  });
  const [prepared, setPrepared] = useState<StatementSource | undefined>(saved?.prepared);
  const [rows, setRows] = useState<StatementTransaction[]>(saved?.rows ?? []);
  const [accountId, setAccountId] = useState(saved?.accountId ?? "");
  const [reviewed, setReviewed] = useState(false);
  const [busy, setBusy] = useState(false);
  const submitting = useRef(false);
  const [error, setError] = useState("");
  const [importId, setImportId] = useState(saved?.importId ?? "");
  const [dirty, setDirty] = useState(!!saved?.rows?.length);
  const [sourceRun, setSourceRun] = useState(saved?.runId ?? runId);
  const suggestions = documentSuggestions(
    source && source.runId === sourceRun ? source.fields : undefined,
  );
  useEffect(() => onSourceRunChange?.(sourceRun), [onSourceRunChange, sourceRun]);
  const accounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(),
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
    enabled: !!bookId,
  });
  useEffect(() => {
    if (dirty) return;
    setRows(documentSuggestions(fields).statement.transactions);
    setSourceRun(runId);
  }, [fields, dirty, runId]);
  useEffect(() => {
    if (!rows.length || busy || submitting.current) return;
    try {
      localStorage.setItem(
        storageKey,
        JSON.stringify({ rows, accountId, importId, runId: sourceRun, prepared }),
      );
    } catch {
      setError(
        "This device could not save the statement review. Keep this screen open until you finish.",
      );
    }
  }, [rows, accountId, importId, sourceRun, storageKey, prepared, busy]);
  const patch = (index: number, field: keyof StatementTransaction, value: string) => {
    setDirty(true);
    setReviewed(false);
    setRows((prev) => prev.map((row, i) => (i === index ? { ...row, [field]: value } : row)));
  };
  const submit = async () => {
    if (!sourceRun || !bookId || !reviewed || submitting.current) return;
    submitting.current = true;
    setBusy(true);
    setError("");
    try {
      const snapshot = { rows, accountId, importId, runId: sourceRun };
      let savedSource = prepared;
      localStorage.setItem(storageKey, JSON.stringify({ ...snapshot, prepared: savedSource }));
      statementCsv(rows);
      const id = await importReviewedStatement({
        evidenceId,
        runId: sourceRun,
        bankAccountId: accountId,
        bookId,
        rows,
        prepared,
        onPrepared: (source) => {
          savedSource = source;
          localStorage.setItem(
            storageKey,
            JSON.stringify({ rows, accountId, importId, runId: sourceRun, prepared: source }),
          );
          setPrepared(source);
        },
      });
      localStorage.setItem(
        storageKey,
        JSON.stringify({ ...snapshot, importId: id, prepared: savedSource }),
      );
      setImportId(id);
    } catch (reason) {
      setError(
        reason instanceof Error
          ? reason.message
          : "The statement could not be imported. Your review is still here.",
      );
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  };
  return (
    <CardShell
      title="Statement transactions"
      subtitle="Check every row against the original before importing into Banking."
    >
      <Illustration name="banking" width={150} />
      <div className="lm-form">
        {suggestions.statement.account_reference ? (
          <Text variant="small">Account on source: {suggestions.statement.account_reference}</Text>
        ) : null}
        {suggestions.statement.period_start || suggestions.statement.period_end ? (
          <Text variant="small">
            Period: {suggestions.statement.period_start ?? "Unknown"} to{" "}
            {suggestions.statement.period_end ?? "Unknown"}
          </Text>
        ) : null}
        {suggestions.statement.opening_balance ? (
          <Text variant="small">Opening balance: {suggestions.statement.opening_balance}</Text>
        ) : null}
        {suggestions.statement.closing_balance ? (
          <Text variant="small">Closing balance: {suggestions.statement.closing_balance}</Text>
        ) : null}
        {rows.length ? (
          <>
            <Text variant="small" color="secondary">
              {rows.length} suggested transactions. Negative amounts mean money out; positive
              amounts mean money in.
            </Text>
            {rows.map((row, index) => (
              <fieldset
                disabled={busy || !!importId}
                key={index}
                style={{
                  border: "1px solid var(--lm-border-default)",
                  borderRadius: 12,
                  padding: 12,
                }}
              >
                <legend>
                  Transaction {index + 1}
                  {row.source_page ? ` · page ${row.source_page}` : ""}
                </legend>
                <div className="lm-form-grid">
                  <FormField label="Date">
                    <TextField
                      type="date"
                      aria-label={`Transaction ${index + 1} date`}
                      value={row.date}
                      onChange={(e) => patch(index, "date", e.target.value)}
                    />
                  </FormField>
                  <FormField label="Signed amount">
                    <TextField
                      aria-label={`Transaction ${index + 1} amount`}
                      value={row.amount}
                      inputMode="decimal"
                      onChange={(e) => patch(index, "amount", e.target.value)}
                    />
                  </FormField>
                  <FormField label="Currency">
                    <TextField
                      aria-label={`Transaction ${index + 1} currency`}
                      value={row.currency}
                      maxLength={3}
                      onChange={(e) => patch(index, "currency", e.target.value.toUpperCase())}
                    />
                  </FormField>
                  <FormField label="Reference">
                    <TextField
                      aria-label={`Transaction ${index + 1} reference`}
                      value={row.reference}
                      onChange={(e) => patch(index, "reference", e.target.value)}
                    />
                  </FormField>
                </div>
                <FormField label="Description">
                  <TextField
                    aria-label={`Transaction ${index + 1} description`}
                    value={row.description}
                    onChange={(e) => patch(index, "description", e.target.value)}
                  />
                </FormField>
              </fieldset>
            ))}
            <FormField label="Import to bank account">
              <Select
                aria-label="Import to bank account"
                value={accountId}
                disabled={busy || !!importId}
                onChange={(e) => {
                  setAccountId(e.target.value);
                  setReviewed(false);
                }}
              >
                <option value="">Choose a bank account…</option>
                {(accounts.data ?? [])
                  .filter((a) => a.bank_account_id)
                  .map((a) => (
                    <option key={a.cash_account_id} value={a.bank_account_id ?? ""}>
                      {a.cash_key} · {a.currency}
                    </option>
                  ))}
              </Select>
            </FormField>
            {accounts.error ? (
              <Text role="alert">
                Bank accounts could not load.{" "}
                <button onClick={() => void accounts.refetch()}>Retry</button>
              </Text>
            ) : null}
            <label style={{ display: "flex", gap: 10 }}>
              <input
                type="checkbox"
                checked={reviewed}
                disabled={busy || !!importId}
                onChange={(e) => {
                  setReviewed(e.target.checked);
                  setDirty(true);
                }}
              />
              I checked these rows, their signs, and the destination account against the original.
            </label>
            {error ? <Text role="alert">{error}</Text> : null}
            {importId ? (
              <>
                <Text role="status">
                  Transactions imported. Match them in Banking; no journal entries were posted.
                </Text>
                <Button onClick={() => navigate(`/app/money/bank?import=${importId}`)}>
                  Open Banking
                </Button>
              </>
            ) : (
              <Button
                disabled={!reviewed || !accountId || !bookId || !sourceRun}
                loading={busy}
                onClick={() => void submit()}
              >
                Import reviewed transactions
              </Button>
            )}
          </>
        ) : (
          <Text variant="small" color="secondary">
            No transaction rows are available yet. Extract with your configured AI provider for
            suggestions, or use a CSV/OFX statement in Banking. This document will not create a
            supplier bill.
          </Text>
        )}
      </div>
    </CardShell>
  );
}
