//! Apply one of a firm's templates to the open workspace: its missing accounts,
//! its wording for accounts nothing has used, and the setup steps it leaves out.
//! Accounts with entries stay as they are, and the result says which and why.

import { useState } from "react";
import { useMutation, useQueries, useQueryClient } from "@tanstack/react-query";
import {
  onboardingApi,
  type Firm,
  type FirmTemplateSummary,
  type TemplateApplied,
} from "@finops/api-client";
import {
  Button,
  DialogClose,
  Field,
  InlineError,
  Select,
  SuccessMark,
} from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { useFirms } from "../firm/api";
import { setupKeys, setupRefusal, useAttempt } from "./api";
import { counted } from "./parts";

export interface OfferedTemplate {
  firm: Firm;
  template: FirmTemplateSummary;
}

/** The templates of every firm the person is in. Empty for everyone else. */
export function useOfferedTemplates(): OfferedTemplate[] {
  const firms = useFirms().data ?? [];
  const reads = useQueries({
    queries: firms.map((firm) => ({
      queryKey: setupKeys.templates(firm.id),
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        onboardingApi.templates(firm.id, { signal }),
    })),
  });
  return reads.flatMap((read, index) =>
    (read.data ?? []).map((template) => ({ firm: firms[index]!, template })),
  );
}

function Applied({ result }: { result: TemplateApplied }): React.JSX.Element {
  const parts = [
    result.created.length ? `${result.created.length} added` : null,
    result.updated.length ? `${result.updated.length} changed` : null,
    result.kept ? `${result.kept} left as they were` : null,
  ].filter(Boolean);
  return (
    <div role="status" className="flex flex-col gap-4">
      <div className="flex items-center gap-3">
        <SuccessMark />
        <div className="flex flex-col">
          <span className="text-base font-medium text-text">{`${result.template.name} applied`}</span>
          <span className="text-sm text-text-2">
            {parts.length ? `Accounts: ${parts.join(", ")}` : "The chart already matched."}
          </span>
        </div>
      </div>
      {result.kept_rows.length > 0 ? (
        <ul className="m-0 flex list-none flex-col gap-2 p-0 text-sm">
          {result.kept_rows.map((row) => (
            <li key={row.code} className="flex flex-col">
              <span className="font-medium text-text">{`${row.code} ${row.name}`}</span>
              <span className="text-text-2">{row.messages.join(" ")}</span>
            </li>
          ))}
        </ul>
      ) : null}
      <div className="flex justify-end">
        <DialogClose asChild>
          <Button variant="primary">Done</Button>
        </DialogClose>
      </div>
    </div>
  );
}

export function ApplyTemplate({
  templates,
}: {
  templates: readonly OfferedTemplate[];
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("setup.template.apply");
  const [picked, setPicked] = useState<string | null>(
    templates.length === 1 ? (templates[0]?.template.id ?? null) : null,
  );
  const several = new Set(templates.map(({ firm }) => firm.id)).size > 1;
  const chosen = templates.find(({ template }) => template.id === picked);
  const apply = useMutation({
    mutationFn: ({ firm, template }: OfferedTemplate) => {
      const input = { firm_id: firm.id, template_id: template.id };
      return attempt.run<TemplateApplied>(input, (key) => onboardingApi.applyTemplate(input, key));
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: setupKeys.all(tenant) });
      void client.invalidateQueries({ queryKey: workspaceKeys.books(tenant) });
      void client.invalidateQueries({ queryKey: workspaceKeys.accounts(tenant) });
    },
  });
  if (apply.data) return <Applied result={apply.data} />;
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (chosen && !apply.isPending) apply.mutate(chosen);
      }}
    >
      <Field label="Template">
        {({ id, ...aria }) => (
          <Select
            {...aria}
            id={id}
            value={picked}
            onValueChange={setPicked}
            disabled={apply.isPending}
            options={templates.map(({ firm, template }) => ({
              value: template.id,
              label: [
                template.name,
                several ? firm.name : null,
                counted(template.account_count, "account"),
              ]
                .filter(Boolean)
                .join(" · "),
            }))}
          />
        )}
      </Field>
      {apply.isError ? (
        <InlineError
          message={setupRefusal(apply.error, "The template could not be applied. Try again.")}
        />
      ) : null}
      <div className="flex justify-end gap-2">
        <DialogClose asChild>
          <Button variant="secondary">Cancel</Button>
        </DialogClose>
        <Button type="submit" variant="primary" pending={apply.isPending} disabled={!chosen}>
          Apply
        </Button>
      </div>
    </form>
  );
}
