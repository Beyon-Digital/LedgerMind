//! `/app/setup/chart`: fill the chart of accounts from the country's starter
//! chart or from a CSV file. Both show every row and what would happen to it
//! before anything is written. The open tab lives in the address.
//!
//! Expression: a quiet working table. The one accent is the header's action,
//! which says how many accounts it adds. Rows with a problem come first, in
//! words, and stop the import.

import { useState } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CHART_IMPORT_MAX_BYTES,
  canImportChart,
  onboardingApi,
  type ChartApplied,
  type ChartPlanCounts,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Download, FileUp, Plus } from "@finops/ui/icons";
import {
  Button,
  Checkbox,
  EmptyState,
  FilePicker,
  InlineError,
  Label,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  toast,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { invalidateLedgerWrites } from "../../lib/query";
import { replace, useSearch } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { ChartPlanTable } from "./ChartPlanTable";
import { CHART_HREF, PAGE, setupKeys, setupRefusal, useAttempt } from "./api";
import { LoadFailed, Loading, counted } from "./parts";

type Source = "starter" | "csv";

const EXAMPLE =
  "Code,Name,Type,Parent\n1000,Cash,Asset,\n1010,Petty cash,Asset,1000\n4000,Sales,Income,\n6300,Rent,Expense,\n";

function downloadExample(): void {
  const url = URL.createObjectURL(new Blob([EXAMPLE], { type: "text/csv;charset=utf-8" }));
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = "chart-of-accounts.csv";
  anchor.click();
  URL.revokeObjectURL(url);
}

const willChange = (counts: ChartPlanCounts): number => counts.create + counts.update;

/** "Add 12 accounts", or "Update 3 accounts" when none is new. */
function actionLabel(counts: ChartPlanCounts | undefined): string {
  if (!counts || willChange(counts) === 0) return "Add accounts";
  return `${counts.create > 0 ? "Add" : "Update"} ${counted(willChange(counts), "account")}`;
}

function appliedWords(result: ChartApplied): string {
  const parts = [
    result.created.length ? `${counted(result.created.length, "account")} added` : null,
    result.updated.length ? `${result.updated.length} changed` : null,
  ].filter(Boolean);
  return parts.join(", ") || "Nothing to change";
}

/** Read the chart again wherever it is shown. */
function useChartChanged(): () => void {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  return () => {
    void client.invalidateQueries({ queryKey: setupKeys.all(tenant) });
    void invalidateLedgerWrites(client, tenant);
  };
}

function Frame({
  source,
  action,
  children,
}: {
  source: Source;
  action: React.ReactNode;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <div className={PAGE}>
      <PageHeader title="Set up accounts" actions={action} />
      <Tabs
        value={source}
        onValueChange={(next) => replace(next === "csv" ? `${CHART_HREF}?from=csv` : CHART_HREF)}
        className="flex flex-col gap-4"
      >
        <TabsList aria-label="Where the accounts come from">
          <TabsTrigger value="starter">Starter chart</TabsTrigger>
          <TabsTrigger value="csv">CSV file</TabsTrigger>
        </TabsList>
        <TabsContent value={source} className="flex flex-col gap-4">
          {children}
        </TabsContent>
      </Tabs>
    </div>
  );
}

function StarterChart(): React.JSX.Element {
  const tenant = useActiveTenant();
  const changed = useChartChanged();
  const attempt = useAttempt("setup.chart.apply_starter");
  const [replaceUnused, setReplaceUnused] = useState(false);
  const preview = useQuery({
    queryKey: setupKeys.starter(tenant, replaceUnused),
    placeholderData: keepPreviousData,
    queryFn: ({ signal }) =>
      onboardingApi.starterChart({ replace_unused: replaceUnused }, { signal }),
  });
  const apply = useMutation({
    mutationFn: () => {
      const input = { replace_unused: replaceUnused };
      return attempt.run<ChartApplied>(input, (key) => onboardingApi.applyStarterChart(input, key));
    },
    onSuccess: (result) => {
      toast.success(appliedWords(result));
      changed();
    },
  });
  const counts = preview.data?.counts;
  const ready =
    preview.isSuccess && !preview.isPlaceholderData && willChange(preview.data.counts) > 0;
  return (
    <Frame
      source="starter"
      action={
        <HeaderAction
          icon={Plus}
          label={actionLabel(counts)}
          primary
          disabled={!ready || apply.isPending}
          onClick={() => apply.mutate()}
        />
      }
    >
      <div className="flex items-center">
        <Checkbox
          id="replace-unused"
          checked={replaceUnused}
          disabled={apply.isPending}
          onCheckedChange={(next) => setReplaceUnused(next === true)}
        />
        <Label htmlFor="replace-unused">Also rename unused accounts</Label>
      </div>
      {apply.isError ? (
        <InlineError
          message={setupRefusal(apply.error, "The accounts could not be added. Try again.")}
        />
      ) : null}
      {preview.isPending ? (
        <Loading label="Loading the starter chart" />
      ) : preview.isError ? (
        <LoadFailed
          message="We couldn’t load the starter chart."
          onRetry={() => void preview.refetch()}
        />
      ) : (
        <ChartPlanTable
          label="Starter chart"
          rows={preview.data.rows}
          counts={preview.data.counts}
        />
      )}
    </Frame>
  );
}

function CsvChart(): React.JSX.Element {
  const changed = useChartChanged();
  const attempt = useAttempt("core.accounts.import_csv");
  const [file, setFile] = useState<File | null>(null);
  const [tooBig, setTooBig] = useState(false);
  const preview = useMutation({
    mutationFn: async (chosen: File) => {
      const csv = await chosen.text();
      return { csv, plan: await onboardingApi.previewChartImport(csv) };
    },
  });
  const load = useMutation({
    mutationFn: (input: { csv: string; preview_digest: string }) =>
      attempt.run<ChartApplied>(input, (key) => onboardingApi.importChart(input, key)),
    onSuccess: (result) => {
      toast.success(appliedWords(result));
      setFile(null);
      preview.reset();
      changed();
    },
    onError: () => {
      // The chart moved, or a row is refused now: show how the file stands.
      if (file) preview.mutate(file);
    },
  });
  const busy = preview.isPending || load.isPending;
  const choose = (chosen: File | undefined) => {
    if (!chosen) return;
    load.reset();
    preview.reset();
    const over = chosen.size > CHART_IMPORT_MAX_BYTES;
    setTooBig(over);
    setFile(over ? null : chosen);
    if (!over) preview.mutate(chosen);
  };
  const plan = preview.data?.plan;
  const ready = file !== null && plan !== undefined && canImportChart(plan);
  return (
    <Frame
      source="csv"
      action={
        <HeaderAction
          icon={Plus}
          label={actionLabel(plan?.counts)}
          primary
          disabled={!ready || busy}
          onClick={() => {
            if (preview.data && plan?.digest) {
              load.mutate({ csv: preview.data.csv, preview_digest: plan.digest });
            }
          }}
        />
      }
    >
      <div className="flex flex-wrap items-center gap-3">
        <FilePicker
          label={file ? "Choose another file" : "Choose a file"}
          icon={FileUp}
          accept=".csv,text/csv"
          disabled={busy}
          onFiles={(files) => choose(files[0])}
        />
        <Button variant="ghost" onClick={downloadExample}>
          <Download aria-hidden="true" />
          Example
        </Button>
        {file ? <span className="min-w-0 truncate text-sm text-text-2">{file.name}</span> : null}
      </div>
      {tooBig ? (
        <InlineError message="That file is over 60 KB. Split it and add it in parts." />
      ) : null}
      {load.isError ? (
        <InlineError
          message={setupRefusal(load.error, "The accounts could not be added. Try again.")}
        />
      ) : null}
      {preview.isPending ? (
        <Loading label="Reading the file" />
      ) : preview.isError ? (
        <LoadFailed
          message="We couldn’t read that file."
          onRetry={() => file && preview.mutate(file)}
        />
      ) : plan ? (
        <>
          {plan.file_problems.length > 0 ? (
            <ul role="alert" className="m-0 list-none p-0 text-sm text-danger">
              {plan.file_problems.map((problem) => (
                <li key={problem}>{problem}</li>
              ))}
            </ul>
          ) : null}
          {plan.ignored_columns.length > 0 ? (
            <p className="m-0 text-sm text-text-2">
              {`Not read: ${plan.ignored_columns.join(", ")}`}
            </p>
          ) : null}
          {plan.rows.length > 0 ? (
            <ChartPlanTable
              key={plan.digest ?? file?.name}
              label="Accounts in the file"
              rows={plan.rows}
              counts={plan.counts}
              fromFile
            />
          ) : null}
        </>
      ) : tooBig ? null : (
        <EmptyState icon="upload" message="No file chosen." />
      )}
    </Frame>
  );
}

export function ChartSetupPage(): React.JSX.Element {
  const csv = new URLSearchParams(useSearch()).get("from") === "csv";
  return csv ? <CsvChart /> : <StarterChart />;
}
