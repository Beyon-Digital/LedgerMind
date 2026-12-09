//! The project list: code, name, customer, status in words and dates, with a
//! debounced search, a status filter and cursor paging. Replaces looking a
//! project up by pasting its id.

import { useState } from "react";
import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { FilterX } from "@finops/ui/icons";
import type { IconName } from "@finops/icons";

import {
  Badge,
  Button,
  EmptyState,
  IconChip,
  InlineError,
  Input,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import { queryError } from "../../lib/ui-hooks";
import { listProjects, suiteKeys, type ProjectRow } from "../suite/api";
import { fmtDate } from "../workbench/helpers";
import { useDebouncedValue } from "../inventory/items";

const PAGE_SIZE = 50;
const ALL = "ALL";

const STATUS_OPTIONS = [
  { value: ALL, label: "All statuses" },
  { value: "DRAFT", label: "Draft" },
  { value: "ACTIVE", label: "Active" },
  { value: "ON_HOLD", label: "On hold" },
  { value: "CLOSED", label: "Closed" },
  { value: "CANCELLED", label: "Cancelled" },
] as const;

/** A project's status in words (sentence case). */
export function lifecycleLabel(lifecycle: string | null | undefined): string {
  const found = STATUS_OPTIONS.find((o) => o.value === lifecycle);
  if (found) return found.label;
  const words = (lifecycle ?? "").replace(/_/g, " ").toLowerCase();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : "Unknown";
}

export function lifecycleTone(lifecycle: string): "neutral" | "success" | "danger" {
  if (lifecycle === "ACTIVE") return "success";
  if (lifecycle === "CANCELLED") return "danger";
  return "neutral";
}

const LIFECYCLE_ICON: Record<string, IconName> = {
  DRAFT: "document",
  ACTIVE: "projects",
  ON_HOLD: "clock",
  CLOSED: "check",
  CANCELLED: "close",
};

const HEAD = "h-10 border-b border-border px-3 text-sm font-medium text-text-2";
const CELL = "h-11 border-b border-border px-3 text-sm text-text";
/** Customer and dates are on the project itself; a phone's row is code, name, status. */
const PHONE_HIDDEN = "hidden sm:table-cell";

export function ProjectsList({
  onOpen,
}: {
  onOpen: (project: ProjectRow) => void;
}): React.JSX.Element {
  const [search, setSearch] = useState("");
  const [status, setStatus] = useState<string>(ALL);
  const q = useDebouncedValue(search.trim());
  const lifecycle = status === ALL ? undefined : status;
  const query = useInfiniteQuery({
    queryKey: [...suiteKeys.projects(q), "paged", lifecycle ?? ALL],
    initialPageParam: undefined as string | undefined,
    placeholderData: keepPreviousData,
    queryFn: ({ pageParam, signal }) =>
      listProjects(
        { q: q || undefined, lifecycle, limit: PAGE_SIZE, cursor: pageParam },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = query.data?.pages.flatMap((page) => page.items) ?? [];
  const filtered = q !== "" || lifecycle !== undefined;
  const nothingYet = !query.isPending && !query.isError && rows.length === 0 && !filtered;

  return (
    <section aria-label="Projects" className="flex flex-col gap-4">
      {/* Nothing to search while there are no projects and no filter is set. */}
      {nothingYet ? null : (
        <div className="flex flex-col gap-3 sm:flex-row">
          <Input
            type="search"
            aria-label="Search projects by code or name"
            placeholder="Code or name"
            value={search}
            onChange={(e) => setSearch(e.currentTarget.value)}
            className="sm:max-w-sm"
          />
          <div className="sm:w-48">
            <Select
              aria-label="Status"
              value={status}
              onValueChange={setStatus}
              options={STATUS_OPTIONS}
            />
          </div>
        </div>
      )}
      {query.isPending ? (
        <div role="status" aria-label="Loading projects" className="flex flex-col gap-2">
          <Skeleton className="h-11 w-full" />
          <Skeleton className="h-11 w-full" />
          <Skeleton className="h-11 w-full" />
        </div>
      ) : query.isError && rows.length === 0 ? (
        <InlineError
          message={`Couldn’t load projects. ${queryError(query.error)}`}
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      ) : rows.length === 0 ? (
        <EmptyState
          icon={filtered ? "filter" : "projects"}
          message={filtered ? "No projects match these filters." : "No projects yet."}
          action={
            filtered ? (
              <Button
                onClick={() => {
                  setSearch("");
                  setStatus(ALL);
                }}
              >
                <FilterX aria-hidden="true" />
                Clear filters
              </Button>
            ) : undefined
          }
        />
      ) : (
        <>
          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-left">
              <thead>
                <tr>
                  <th scope="col" className={HEAD}>
                    Code
                  </th>
                  <th scope="col" className={HEAD}>
                    Name
                  </th>
                  <th scope="col" className={`${HEAD} ${PHONE_HIDDEN}`}>
                    Customer
                  </th>
                  <th scope="col" className={HEAD}>
                    Status
                  </th>
                  <th scope="col" className={`${HEAD} ${PHONE_HIDDEN}`}>
                    Start
                  </th>
                  <th scope="col" className={`${HEAD} ${PHONE_HIDDEN}`}>
                    End
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.map((project) => (
                  <tr key={project.project_id} className="hover:bg-surface-2">
                    <td className={CELL}>{project.code}</td>
                    <td className={CELL}>
                      <span className="flex items-center gap-3">
                        <IconChip
                          icon={LIFECYCLE_ICON[project.lifecycle] ?? "projects"}
                          size="sm"
                        />
                        <button
                          type="button"
                          className="text-left font-medium text-text hover:underline"
                          onClick={() => onOpen(project)}
                        >
                          {project.name}
                        </button>
                      </span>
                    </td>
                    <td className={`${CELL} ${PHONE_HIDDEN}`}>{project.customer_name ?? "—"}</td>
                    <td className={CELL}>
                      <Badge tone={lifecycleTone(project.lifecycle)}>
                        {lifecycleLabel(project.lifecycle)}
                      </Badge>
                    </td>
                    <td className={`${CELL} ${PHONE_HIDDEN} tabular-nums`}>
                      {fmtDate(project.start_date)}
                    </td>
                    <td className={`${CELL} ${PHONE_HIDDEN} tabular-nums`}>
                      {fmtDate(project.end_date)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {query.isError ? (
            <InlineError
              message={`Couldn’t load more projects. ${queryError(query.error)}`}
              action={
                <Button size="compact" onClick={() => void query.fetchNextPage()}>
                  Try again
                </Button>
              }
            />
          ) : null}
          {query.hasNextPage && !query.isError ? (
            <div>
              <Button
                disabled={query.isFetchingNextPage}
                onClick={() => void query.fetchNextPage()}
              >
                {query.isFetchingNextPage ? "Loading" : "Show more"}
              </Button>
            </div>
          ) : null}
        </>
      )}
    </section>
  );
}
