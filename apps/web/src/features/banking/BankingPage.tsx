import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Button, KPIGrid, MetricCard, PageHeader } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant, queryError, shortDate } from "../../lib/ui-hooks";
import { listBankAccounts, suiteKeys } from "../suite/api";
import { BankAccountsSection, OpenAccountDialog } from "./BankAccounts";
import { BankSessionPanel } from "./BankSessionPanel";
import { ImportDialog } from "./ImportDialog";

/** BankingPage — the registered bank accounts, statement import with a review
 * step, and the reconciliation sessions. With no account yet, the one action
 * is to open one. */
export function BankingPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [importOpen, setImportOpen] = useState(false);
  const [openAccount, setOpenAccount] = useState(false);
  const accounts = useQuery({
    queryKey: suiteKeys.bankAccounts(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listBankAccounts({ signal }),
  });
  // One aggregate stats call — never a full vault materialization.
  const stats = useQuery({
    queryKey: workspaceKeys.mediaStats(tenant),
    staleTime: stale.media,
    queryFn: ({ signal }) => accountingApi.mediaStats({ signal }),
  });
  const registered = accounts.data ?? [];
  const loading = accounts.isLoading || stats.isLoading;
  return (
    <div className="lm-page">
      <PageHeader
        title="Banking"
        subtitle="Import statements, match activity, and reconcile without spreadsheet drift."
        actions={
          registered.length > 0 ? (
            <Button icon="upload" onClick={() => setImportOpen(true)}>
              Import statement
            </Button>
          ) : null
        }
      />
      <KPIGrid>
        <MetricCard
          label="Bank accounts"
          value={accounts.data ? String(registered.length) : "—"}
          footer="Registered"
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
      <BankAccountsSection
        accounts={registered}
        loading={accounts.isLoading}
        error={accounts.error ? queryError(accounts.error) : null}
        onRetry={() => void accounts.refetch()}
        onOpen={() => setOpenAccount(true)}
      />
      <BankSessionPanel />
      <OpenAccountDialog open={openAccount} onOpenChange={setOpenAccount} />
      <ImportDialog open={importOpen} onOpenChange={setImportOpen} accounts={registered} />
    </div>
  );
}
