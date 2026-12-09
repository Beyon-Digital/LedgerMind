import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Upload } from "@finops/ui/icons";

import { PageHeader } from "@finops/ui";
import { HeaderAction } from "../../app/HeaderAction";
import { stale } from "../../lib/query";
import { useSearch } from "../../lib/router";
import { useActiveTenant, queryError } from "../../lib/ui-hooks";
import { accountSummaries, listKeys } from "../lists/api";
import { listBankAccounts, suiteKeys } from "../suite/api";
import { BankAccountsSection, OpenAccountDialog } from "./BankAccounts";
import { BankSessionPanel } from "./BankSessionPanel";
import { ImportDialog } from "./ImportDialog";

/** BankingPage — Banking → Accounts: each account's book balance, the lines
 * waiting for review, and statement import. With no account yet, the one action
 * is to open one. "Reconcile" is the same page showing its session alone. */
export function BankingPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [importOpen, setImportOpen] = useState(false);
  const [openAccount, setOpenAccount] = useState(false);
  const accounts = useQuery({
    queryKey: suiteKeys.bankAccounts(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listBankAccounts({ signal }),
  });
  const registered = accounts.data ?? [];
  const query = new URLSearchParams(useSearch());
  // With no account there is nothing to reconcile: the accounts offer to open one.
  const reconciling =
    registered.length > 0 && (query.get("view") === "reconcile" || query.has("session"));
  const summaries = useQuery({
    queryKey: listKeys.accountSummaries(tenant),
    staleTime: stale.overview,
    enabled: registered.length > 0 && !reconciling,
    queryFn: ({ signal }) => accountSummaries({ signal }),
  });
  return (
    <div className="lm-page">
      <PageHeader
        title={reconciling ? "Reconcile" : "Banking"}
        actions={
          registered.length > 0 ? (
            <HeaderAction
              icon={Upload}
              label="Import statement"
              onClick={() => setImportOpen(true)}
            />
          ) : null
        }
      />
      {reconciling ? (
        <BankSessionPanel />
      ) : (
        <BankAccountsSection
          accounts={registered}
          summaries={summaries.data}
          summaryError={summaries.isError ? queryError(summaries.error) : null}
          onRetrySummaries={() => void summaries.refetch()}
          loading={accounts.isLoading}
          error={accounts.error ? queryError(accounts.error) : null}
          onRetry={() => void accounts.refetch()}
          onOpen={() => setOpenAccount(true)}
        />
      )}
      <OpenAccountDialog open={openAccount} onOpenChange={setOpenAccount} />
      <ImportDialog open={importOpen} onOpenChange={setImportOpen} accounts={registered} />
    </div>
  );
}
