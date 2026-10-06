import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Button,
  CardShell,
  DataCard,
  Icon,
  KPIGrid,
  MetricCard,
  Modal,
  PageHeader,
  RecordRow,
  Surface,
  Text,
} from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { activeTenantId } from "../../lib/active-workspace";
import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { invalidateMediaWrites, stale, workspaceKeys } from "../../lib/query";
import { Link, navigate } from "../../lib/router";
import { useActiveTenant, queryError, shortDate } from "../../lib/ui-hooks";
import { BankSessionPanel } from "./BankSessionPanel";
import { runV2Command, listCashAccounts } from "../payments/paymentsLib";
import { Select, FormField } from "@finops/ui";

export function ImportModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}): React.JSX.Element {
  const inputRef = useRef<HTMLInputElement>(null);
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const uploadMutation = useMutation({
    mutationFn: (file: File) => accountingApi.uploadMedia(file),
    onSuccess: () => invalidateMediaWrites(queryClient, activeTenantId() ?? "default"),
  });
  const [state, setState] = useState<"idle" | "done" | "error" | "staged">("idle");
  const [message, setMessage] = useState("");
  const [file, setFile] = useState<File | null>(null);
  const [bankAccountId, setBankAccountId] = useState("");
  const [parser, setParser] = useState("ofx:1");
  const [stageError, setStageError] = useState<string | null>(null);

  const cashAccounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(),
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
    staleTime: stale.accounts,
    enabled: open,
  });
  const bankAccounts = (cashAccounts.data ?? []).filter((a) => a.bank_account_id);

  // Real pipeline: banking.import.stage → parse → commit for OFX files that
  // fit the inline-content cap (8 KiB). Larger files and CSVs that need a
  // declared column mapping stay vault-only — honest, never silently parsed.
  const stageMutation = useMutation({
    mutationFn: async () => {
      if (!file || !bankAccountId) throw new Error("Pick a bank account first.");
      const bytes = Array.from(new Uint8Array(await file.arrayBuffer()));
      const [parserName, parserVersion] = parser.split(":");
      const ext = file.name.toLowerCase().endsWith(".qfx") ? "QFX" : "OFX";
      const staged = await runV2Command(
        "banking.import.stage",
        {
          bank_account_id: bankAccountId,
          source_kind: ext,
          source_name: file.name,
          content: bytes,
          parser_name: parserName ?? "ofx",
          parser_version: Number(parserVersion),
          mapping: {},
        },
        { back: "/app/money/bank" },
      );
      const importId =
        typeof (staged.result as { import_id?: unknown }).import_id === "string"
          ? (staged.result as { import_id: string }).import_id
          : null;
      if (!importId) throw new Error("Stage did not return an import id.");
      await runV2Command(
        "banking.import.parse",
        { import_id: importId },
        { back: "/app/money/bank" },
      );
      const committed = await runV2Command(
        "banking.import.commit",
        { import_id: importId },
        { back: "/app/money/bank" },
      );
      return committed;
    },
    onSuccess: async () => {
      setState("staged");
      setMessage(`${file?.name ?? "File"} parsed and committed — open a matching session below.`);
      setStageError(null);
      await queryClient.invalidateQueries({ queryKey: workspaceKeys.banking() });
    },
    onError: (e) => {
      setStageError(e instanceof Error ? e.message : "Import failed.");
    },
  });

  const pick = async (picked: File | undefined) => {
    if (!picked) return;
    setMessage("");
    setFile(picked);
    setStageError(null);
    try {
      const object = await uploadMutation.mutateAsync(picked);
      setState("done");
      setMessage(object.original_filename ?? picked.name);
    } catch (reason) {
      setState("error");
      setMessage(reason instanceof Error ? reason.message : "Upload failed.");
    }
  };

  const canStage = !!file && !!bankAccountId && file.size <= 8 * 1024 && !stageMutation.isPending;

  return (
    <Modal
      open={open}
      title="Import a statement"
      description="Files land in the document vault — nothing posts to the ledger until a matching session commits them."
      onClose={onClose}
      footer={
        <Button variant="ghost" onClick={onClose}>
          Close
        </Button>
      }
    >
      <Surface
        tone="secondary"
        radius="lg"
        style={{
          display: "flex",
          flexDirection: "column",
          alignItems: "center",
          gap: 8,
          padding: 24,
          textAlign: "center",
        }}
      >
        <Icon name="upload" size={22} style={{ color: "var(--lm-accent-strong)" }} />
        <Text variant="smallMedium" color="primary">
          {uploadMutation.isPending ? "Uploading…" : "Choose a file to store"}
        </Text>
        <Text variant="caption" color="tertiary">
          Up to 25 MB · stored byte-exact in the vault
        </Text>
        <input
          ref={inputRef}
          type="file"
          hidden
          onChange={(event) => void pick(event.target.files?.[0])}
        />
        <Button
          variant="secondary"
          size="sm"
          onClick={() => inputRef.current?.click()}
          disabled={uploadMutation.isPending}
        >
          Browse files
        </Button>
      </Surface>
      {state === "done" && file ? (
        <div style={{ marginTop: 12 }}>
          <Surface tone="secondary" radius="md" style={{ padding: 12 }}>
            <Text variant="small" color="primary">
              {message} is in the vault.{" "}
              <Link href="/app/money/evidence" onClick={onClose}>
                <Text variant="small" color="accent">
                  Open documents
                </Text>
              </Link>
            </Text>
          </Surface>
          {file.size <= 8 * 1024 ? (
            <div style={{ marginTop: 12, display: "grid", gap: 10 }}>
              <FormField label="Bank account">
                <Select
                  value={bankAccountId}
                  onChange={(e) => setBankAccountId(e.target.value)}
                  aria-label="Bank account"
                >
                  <option value="">Choose…</option>
                  {bankAccounts.map((a) => (
                    <option key={a.bank_account_id!} value={a.bank_account_id!}>
                      {a.cash_key} · {a.currency}
                    </option>
                  ))}
                </Select>
              </FormField>
              <FormField label="Parser" hint="Declared, never sniffed.">
                <Select
                  value={parser}
                  onChange={(e) => setParser(e.target.value)}
                  aria-label="Parser"
                >
                  <option value="ofx:1">OFX 1.x (SGML)</option>
                  <option value="ofx:2">OFX 2.x (XML)</option>
                </Select>
              </FormField>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => stageMutation.mutate()}
                disabled={!canStage}
                loading={stageMutation.isPending}
              >
                Parse into bank lines
              </Button>
            </div>
          ) : (
            <Surface tone="secondary" radius="md" style={{ padding: 12, marginTop: 12 }}>
              <Text variant="small" color="secondary">
                This file is over the 8 KiB inline limit — it stays in the vault. Use an OFX/QFX
                export under the limit, or a CSV with a declared column mapping (not yet wired in
                this dialog).
              </Text>
            </Surface>
          )}
        </div>
      ) : null}
      {state === "staged" ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12, marginTop: 12 }}>
          <Text variant="small" color="primary">
            {message}
          </Text>
        </Surface>
      ) : null}
      {stageError ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12, marginTop: 12 }} role="alert">
          <Text variant="small" style={{ color: "var(--lm-danger-default)" }}>
            {stageError}
          </Text>
        </Surface>
      ) : null}
      {state === "error" ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12, marginTop: 12 }} role="alert">
          <Text variant="small" style={{ color: "var(--lm-danger-default)" }}>
            {message}
          </Text>
        </Surface>
      ) : null}
    </Modal>
  );
}

/** BankingPage — cash accounts, document-vault stats, statement import,
 * and the transaction-inbox area (honest empty state until bank lines
 * exist). */
export function BankingPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [importOpen, setImportOpen] = useState(false);
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const accounts = useQuery({
    queryKey: workspaceKeys.accounts(tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listBookAccounts(bookId as string, { signal }),
  });
  // Canonical cash-account source — the same treasury read Treasury and
  // payments use — enriched with the GL account for name/number/balance.
  const cashAccounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
  });
  // One aggregate stats call — never a full vault materialization.
  const stats = useQuery({
    queryKey: workspaceKeys.mediaStats(tenant),
    staleTime: stale.media,
    queryFn: ({ signal }) => accountingApi.mediaStats({ signal }),
  });
  const loading = book.isLoading || accounts.isLoading || cashAccounts.isLoading || stats.isLoading;
  const error =
    (book.error && queryError(book.error)) ||
    (accounts.error && queryError(accounts.error)) ||
    (cashAccounts.error && queryError(cashAccounts.error)) ||
    (stats.error && queryError(stats.error)) ||
    "";
  const accountsById = new Map((accounts.data ?? []).map((account) => [account.id, account]));
  const cash = (cashAccounts.data ?? []).map((row) => ({
    row,
    account: accountsById.get(row.account_id),
  }));
  return (
    <div className="lm-page">
      <PageHeader
        title="Banking"
        subtitle="Import statements, match activity, and reconcile without spreadsheet drift."
        actions={
          <Button icon="upload" onClick={() => setImportOpen(true)}>
            Import statement
          </Button>
        }
      />
      <KPIGrid>
        <MetricCard
          label="Cash accounts"
          value={cashAccounts.data ? String(cash.length) : "—"}
          footer="In the ledger"
          loading={loading}
        />
        <MetricCard
          label="Documents in vault"
          value={stats.data ? String(stats.data.total_objects) : "—"}
          footer="Uploaded files"
          loading={loading}
        />
        <MetricCard
          label="Last imported"
          value={stats.data?.latest_created_at ? shortDate(stats.data.latest_created_at) : "—"}
          footer="Media vault"
          loading={loading}
        />
      </KPIGrid>
      <div className="lm-grid-2">
        <DataCard
          title="Cash & bank accounts"
          loading={loading}
          error={error ? { message: error } : null}
          onRetry={() => {
            void accounts.refetch();
            void cashAccounts.refetch();
            void stats.refetch();
          }}
          empty={{
            title: "No cash accounts yet",
            body: "Treasury setup registers a ledger account as a cash account — payments can only draw on registered accounts.",
            action: (
              <Button
                variant="secondary"
                size="sm"
                onClick={() => navigate("/app/accounting/accounts")}
              >
                Manage accounts
              </Button>
            ),
          }}
          footer={
            <Link href="/app/accounting/accounts" className="fu-link">
              Manage
            </Link>
          }
        >
          {cash.map(({ row, account }) => (
            <RecordRow
              key={row.cash_account_id}
              icon="bank"
              title={account?.account_name ?? row.cash_key}
              subtitle={`${account?.account_number ?? row.cash_key} · ${row.role}`}
              status={{
                label: row.status,
                tone: row.status === "ACTIVE" ? "success" : "neutral",
              }}
              trailingTop={account?.balance}
            />
          ))}
        </DataCard>
        <CardShell
          title="Bring in a statement"
          subtitle="Statements are stored in the document vault, ready for matching and OCR extraction."
        >
          <div
            style={{
              display: "flex",
              flexDirection: "column",
              alignItems: "center",
              gap: 10,
              padding: "18px 0 8px",
            }}
          >
            <Icon name="upload" size={26} style={{ color: "var(--lm-accent-strong)" }} />
            <Button variant="secondary" onClick={() => setImportOpen(true)}>
              Choose a file
            </Button>
          </div>
        </CardShell>
      </div>
      <BankSessionPanel />
      <ImportModal open={importOpen} onClose={() => setImportOpen(false)} />
    </div>
  );
}
