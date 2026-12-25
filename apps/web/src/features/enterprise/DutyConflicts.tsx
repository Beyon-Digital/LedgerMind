//! People and API keys whose access lets one of them do two things that should
//! take two: for the owner and whoever reads the audit log.

import { useQuery } from "@tanstack/react-query";
import { enterpriseApi, type DutyConflictPerson } from "@finops/api-client";
import { CircleAlert, CircleCheck } from "@finops/ui/icons";

import { useActiveTenant } from "../../lib/ui-hooks";
import { roleLabel } from "../settings/team-roles";
import { enterpriseKeys } from "./api";
import { LIST, LoadFailed, Loading, Section } from "./parts";

function who(person: DutyConflictPerson): string {
  const name = person.label?.trim();
  if (person.api_key_id) return name ? `${name} (API key)` : "An API key";
  return name || "A member with no name";
}

const roleOf = (person: DutyConflictPerson) =>
  person.role === "API_KEY" ? null : (person.role_name ?? roleLabel(person.role));

export function DutyConflicts(): React.JSX.Element {
  const tenant = useActiveTenant();
  const query = useQuery({
    queryKey: enterpriseKeys.duties(tenant),
    queryFn: ({ signal }) => enterpriseApi.dutyConflicts({ signal }),
    retry: false,
  });
  const report = query.data;
  const conflicted = report?.people.filter((person) => person.conflicts.length > 0) ?? [];
  return (
    <Section title="Duty conflicts" icon="warning">
      {query.isPending ? (
        <Loading label="Checking duties" />
      ) : !report ? (
        <LoadFailed what="the duty check" onRetry={() => void query.refetch()} />
      ) : conflicted.length === 0 ? (
        <p className="flex items-center gap-2 text-sm text-text">
          <CircleCheck aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
          <span>
            None among {report.checked} {report.checked === 1 ? "person or key" : "people and keys"}
          </span>
        </p>
      ) : (
        <ul aria-label="Duty conflicts" className={LIST}>
          {conflicted.map((person) => (
            <li key={person.membership_id} className="flex flex-col gap-2 py-3">
              <span className="text-base font-medium text-text">
                {who(person)}
                {roleOf(person) ? (
                  <span className="text-sm font-normal text-text-2"> · {roleOf(person)}</span>
                ) : null}
              </span>
              <ul className="flex flex-col gap-1">
                {person.conflicts.map((rule) => (
                  <li key={rule.code} className="flex items-start gap-2 text-sm text-text">
                    <CircleAlert
                      aria-hidden="true"
                      className="mt-px size-4 shrink-0 stroke-icon text-text-2"
                    />
                    <span>{rule.reason}</span>
                  </li>
                ))}
              </ul>
            </li>
          ))}
        </ul>
      )}
    </Section>
  );
}
