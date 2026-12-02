import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Upload } from "lucide-react";

import { KPIGrid, MetricCard, PageHeader } from "@finops/ui";
import { HeaderAction } from "../../app/HeaderAction";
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
  return (
    <div className="lm-page">
      <PageHeader
        title="Banking"
        actions={
          registered.length > 0 ? (
            <HeaderAction
              icon={Upload}
              label="Import statement"
              primary
              onClick={() => setImportOpen(true)}
            />
          ) : null
        }
      />
      {stats.data?.latest_created_at ? (
        <KPIGrid>
          <MetricCard label="Documents in vault" value={String(stats.data.total_objects)} />
          <MetricCard label="Last imported" value={shortDate(stats.data.latest_created_at)} />
        </KPIGrid>
      ) : null}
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
