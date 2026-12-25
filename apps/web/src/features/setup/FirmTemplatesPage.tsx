//! `/app/firm/templates`: the charts and setup choices a firm keeps to set up
//! clients the same way. Anyone in the firm reads them; a partner or manager
//! saves the open workspace's chart as one, replaces one of the same name and
//! takes one out of use. Applying happens in the client's own Setup.
//!
//! Expression: a quiet list. The one primary action is Save.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  OPTIONAL_SETUP_STEPS,
  chartTypeLabel,
  onboardingApi,
  type Firm,
  type FirmTemplateSummary,
  type OptionalSetupStep,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Archive, Plus } from "@finops/ui/icons";
import {
  Button,
  Checkbox,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  Field,
  InlineError,
  Input,
  Label,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  toast,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { accountingApi } from "../../lib/accounting-api";
import { formatDate } from "../../lib/dates";
import { useOpener } from "../../lib/opener";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { workspaceLabel } from "../../lib/workspace-order";
import { useFirmContext } from "../firm/api";
import { PAGE, setupKeys, templateRefusal } from "./api";
import { LoadFailed, Loading, counted } from "./parts";

const TITLE = "Templates";

const STEP_LABELS: Record<OptionalSetupStep, string> = {
  tax_registration: "Tax registration",
  opening_balances: "Opening balances",
  bank_account: "Bank account",
};

const stepsWords = (steps: readonly OptionalSetupStep[]): string =>
  steps.map((step) => STEP_LABELS[step]).join(", ");

function SaveForm({
  firm,
  templates,
  onSaved,
}: {
  firm: Firm;
  templates: readonly FirmTemplateSummary[];
  onSaved: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const source = tenants.data?.tenant_mappings.find((mapping) => mapping.tenant_id === tenant);
  const chart = useQuery({
    queryKey: setupKeys.chartTemplate(tenant),
    staleTime: 0,
    queryFn: ({ signal }) => onboardingApi.chartTemplate({ signal }),
  });
  const [name, setName] = useState("");
  // Null until the person changes it: the workspace's own choices stand.
  const [picked, setPicked] = useState<readonly OptionalSetupStep[] | null>(null);
  const notNeeded = picked ?? chart.data?.not_needed ?? [];
  const same = templates.find(
    (template) => template.name.toLowerCase() === name.trim().toLowerCase(),
  );
  const save = useMutation({
    mutationFn: () => {
      const input = {
        name: name.trim(),
        description: same?.description ?? "",
        accounts: chart.data?.accounts ?? [],
        not_needed: [...notNeeded],
      };
      return same
        ? onboardingApi.updateTemplate(firm.id, same.id, same.version, input)
        : onboardingApi.createTemplate(firm.id, input);
    },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: setupKeys.templates(firm.id) });
      toast.success(same ? "Template replaced" : "Template saved");
      onSaved();
    },
    // It may have been changed by someone else: compare with the latest next time.
    onError: () => client.invalidateQueries({ queryKey: setupKeys.templates(firm.id) }),
  });
  if (chart.isPending) return <Loading label="Reading the chart" />;
  if (chart.isError) {
    return (
      <LoadFailed
        message="We couldn’t read this workspace’s chart."
        onRetry={() => void chart.refetch()}
      />
    );
  }
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (name.trim() && !save.isPending) save.mutate();
      }}
    >
      <p className="m-0 text-sm text-text-2">
        {[
          source ? workspaceLabel(source) : "Open workspace",
          counted(chart.data.accounts.length, "account"),
        ].join(" · ")}
      </p>
      <Field label="Name">
        {({ id, invalid, ...aria }) => (
          <Input
            {...aria}
            id={id}
            invalid={invalid}
            value={name}
            maxLength={120}
            autoComplete="off"
            disabled={save.isPending}
            onChange={(event) => setName(event.target.value)}
          />
        )}
      </Field>
      <fieldset className="m-0 flex flex-col border-0 p-0">
        <legend className="p-0 text-sm font-medium text-text">Not needed</legend>
        {OPTIONAL_SETUP_STEPS.map((step) => (
          <div key={step} className="flex items-center">
            <Checkbox
              id={`skip-${step}`}
              checked={notNeeded.includes(step)}
              disabled={save.isPending}
              onCheckedChange={(next) =>
                setPicked(
                  next === true ? [...notNeeded, step] : notNeeded.filter((held) => held !== step),
                )
              }
            />
            <Label htmlFor={`skip-${step}`}>{STEP_LABELS[step]}</Label>
          </div>
        ))}
      </fieldset>
      {save.isError ? <InlineError message={templateRefusal(save.error)} /> : null}
      <div className="flex justify-end gap-2">
        <DialogClose asChild>
          <Button variant="secondary">Cancel</Button>
        </DialogClose>
        <Button
          type="submit"
          variant="primary"
          pending={save.isPending}
          disabled={!name.trim() || chart.data.accounts.length === 0}
        >
          {same ? "Replace" : "Save"}
        </Button>
      </div>
    </form>
  );
}

function TemplateChart({
  firm,
  template,
}: {
  firm: Firm;
  template: FirmTemplateSummary;
}): React.JSX.Element {
  const detail = useQuery({
    queryKey: setupKeys.template(firm.id, template.id),
    queryFn: ({ signal }) => onboardingApi.template(firm.id, template.id, { signal }),
  });
  if (detail.isPending) return <Loading label="Loading the template" />;
  if (detail.isError) {
    return <LoadFailed message="We couldn’t load it." onRetry={() => void detail.refetch()} />;
  }
  return (
    <Table aria-label={`${template.name} accounts`}>
      <TableHeader>
        <TableRow>
          <TableHead>Code</TableHead>
          <TableHead>Account</TableHead>
          <TableHead>Type</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {detail.data.accounts.map((account) => (
          <TableRow key={account.code}>
            <TableCell className="tabular-nums">{account.code}</TableCell>
            <TableCell>{account.name}</TableCell>
            <TableCell>{chartTypeLabel(account.type)}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

function Templates({ firm }: { firm: Firm }): React.JSX.Element {
  const client = useQueryClient();
  const { compact } = useViewport();
  const opener = useOpener();
  const canManage = firm.firm_role !== "STAFF";
  const [saving, setSaving] = useState(false);
  const [viewing, setViewing] = useState<FirmTemplateSummary | null>(null);
  const [archiving, setArchiving] = useState<FirmTemplateSummary | null>(null);
  const templates = useQuery({
    queryKey: setupKeys.templates(firm.id),
    queryFn: ({ signal }) => onboardingApi.templates(firm.id, { signal }),
  });
  const archive = useMutation({
    mutationFn: (template: FirmTemplateSummary) =>
      onboardingApi.archiveTemplate(firm.id, template.id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: setupKeys.templates(firm.id) });
      setArchiving(null);
      toast.success("Template archived");
    },
  });
  const save = () => {
    opener.remember();
    setSaving(true);
  };
  const rows = templates.data ?? [];
  return (
    <div className={PAGE}>
      <PageHeader
        title={TITLE}
        actions={
          canManage ? (
            <HeaderAction icon={Plus} label="Save as template" primary onClick={save} />
          ) : null
        }
      />
      {templates.isPending ? (
        <Loading label="Loading templates" />
      ) : templates.isError ? (
        <LoadFailed
          message="We couldn’t load the templates."
          onRetry={() => void templates.refetch()}
        />
      ) : rows.length === 0 ? (
        <EmptyState
          icon="documents"
          message="No templates yet."
          action={
            canManage ? (
              <Button variant="primary" onClick={save}>
                <Plus aria-hidden="true" />
                Save this workspace’s chart
              </Button>
            ) : undefined
          }
        />
      ) : (
        <Table aria-label={TITLE}>
          <TableHeader>
            <TableRow>
              <TableHead>Template</TableHead>
              <TableHead numeric>Accounts</TableHead>
              {compact ? null : <TableHead>Not needed</TableHead>}
              {compact ? null : <TableHead>Changed</TableHead>}
              {canManage ? (
                <TableHead>
                  <span className="sr-only">Actions</span>
                </TableHead>
              ) : null}
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((template) => (
              <TableRow key={template.id}>
                <TableCell>
                  <Button
                    variant="ghost"
                    className="h-auto min-h-8 shrink justify-start whitespace-normal px-2 py-1 text-left pointer-coarse:h-auto pointer-coarse:min-h-11"
                    onClick={() => {
                      opener.remember();
                      setViewing(template);
                    }}
                  >
                    <span className="text-base font-medium">{template.name}</span>
                  </Button>
                  {compact && template.not_needed.length > 0 ? (
                    <span className="block px-2 text-xs text-text-2">
                      {`Not needed: ${stepsWords(template.not_needed)}`}
                    </span>
                  ) : null}
                </TableCell>
                <TableCell numeric>{template.account_count}</TableCell>
                {compact ? null : <TableCell>{stepsWords(template.not_needed) || "—"}</TableCell>}
                {compact ? null : (
                  <TableCell>
                    {formatDate(template.updated_at, { dateStyle: "medium" }) ?? "—"}
                  </TableCell>
                )}
                {canManage ? (
                  <TableCell className="text-right">
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Archive ${template.name}`}
                      title="Archive"
                      onClick={() => {
                        archive.reset();
                        opener.remember();
                        setArchiving(template);
                      }}
                    >
                      <Archive aria-hidden="true" />
                    </Button>
                  </TableCell>
                ) : null}
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}

      <Dialog open={saving} onOpenChange={setSaving}>
        <DialogContent title="Save as template" onCloseAutoFocus={opener.restore}>
          <SaveForm firm={firm} templates={rows} onSaved={() => setSaving(false)} />
        </DialogContent>
      </Dialog>
      <Dialog open={viewing !== null} onOpenChange={(open) => !open && setViewing(null)}>
        <DialogContent title={viewing?.name ?? TITLE} size="lg" onCloseAutoFocus={opener.restore}>
          {viewing ? <TemplateChart firm={firm} template={viewing} /> : null}
        </DialogContent>
      </Dialog>
      <Dialog
        open={archiving !== null}
        onOpenChange={(open) => {
          if (!open && !archive.isPending) setArchiving(null);
        }}
      >
        <DialogContent
          title="Archive this template?"
          description={`${archiving?.name ?? "It"} can no longer be applied. Clients keep their charts.`}
          onCloseAutoFocus={opener.restore}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary">Cancel</Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                pending={archive.isPending}
                onClick={() => archiving && archive.mutate(archiving)}
              >
                Archive
              </Button>
            </>
          }
        >
          {archive.isError ? <InlineError message={templateRefusal(archive.error)} /> : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

export function FirmTemplatesPage(): React.JSX.Element {
  const { query, firm } = useFirmContext();
  if (firm) return <Templates key={firm.id} firm={firm} />;
  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} />
      {query.isPending ? (
        <Loading label="Loading templates" />
      ) : query.isError ? (
        <LoadFailed message="We couldn’t load your firm." onRetry={() => void query.refetch()} />
      ) : (
        <EmptyState
          icon="group"
          message="You are not in a firm yet."
          action={
            <Button variant="secondary" onClick={() => navigate("/app/firm")}>
              Clients
            </Button>
          }
        />
      )}
    </div>
  );
}
