//! A copy of the workspace, or of the audit log, prepared by the server and
//! kept for a few days. Asking for one, and every download, is logged.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, Plus } from "@finops/ui/icons";
import {
  enterpriseApi,
  exportPending,
  type ExportKind,
  type ExportStatus,
  type WorkspaceExport,
} from "@finops/api-client";
import {
  Badge,
  Button,
  DatePicker,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  RadioGroup,
  RadioOption,
} from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import { useOpener } from "../../lib/opener";
import { saveFile } from "../../lib/save-file";
import { useActiveTenant } from "../../lib/ui-hooks";
import { enterpriseKeys, enterpriseMessage } from "./api";
import { LIST, LoadFailed, Loading, Section } from "./parts";

const POLL_MS = 5_000;

const STATUS: Record<ExportStatus, { label: string; tone: "neutral" | "success" | "danger" }> = {
  queued: { label: "Waiting", tone: "neutral" },
  running: { label: "Preparing", tone: "neutral" },
  ready: { label: "Ready", tone: "success" },
  failed: { label: "Failed", tone: "danger" },
  expired: { label: "Deleted", tone: "neutral" },
};

const day = (iso: string | null) => formatDate(iso, { dateStyle: "medium" }) ?? "";

/** `1.4 MB`. A size on screen only, never a figure of the books. */
export function sizeWords(bytes: number): string {
  if (bytes < 1000) return `${bytes} bytes`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1000;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

function title(item: WorkspaceExport): string {
  if (item.kind === "workspace") return "Whole workspace";
  const from = item.from ? day(item.from) : null;
  const to = item.to ? day(item.to) : null;
  return from && to
    ? `Audit log, ${from} to ${to}`
    : from
      ? `Audit log from ${from}`
      : to
        ? `Audit log to ${to}`
        : "Audit log";
}

function RequestDialog({
  keepDays,
  onClose,
  onCloseFocus,
}: {
  keepDays: number;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [kind, setKind] = useState<ExportKind>("workspace");
  const [from, setFrom] = useState<string | null>(null);
  const [to, setTo] = useState<string | null>(null);
  const backwards = kind === "audit" && from !== null && to !== null && from > to;
  const request = useMutation({
    meta: { success: "Export started" },
    mutationFn: async () => {
      await enterpriseApi.requestExport({
        kind,
        ...(kind === "audit" && from ? { from } : {}),
        ...(kind === "audit" && to ? { to } : {}),
      });
      await client.invalidateQueries({ queryKey: enterpriseKeys.exports(tenant) });
    },
    onSuccess: onClose,
  });
  return (
    <Dialog open onOpenChange={(open) => (!open && !request.isPending ? onClose() : undefined)}>
      <DialogContent
        title="New export"
        description={`Its files are deleted after ${keepDays} days.`}
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={request.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={request.isPending}
              disabled={backwards}
              onClick={() => request.mutate()}
            >
              Start export
            </Button>
          </>
        }
      >
        <RadioGroup
          aria-label="What to export"
          value={kind}
          onValueChange={(next) => setKind(next as ExportKind)}
          disabled={request.isPending}
        >
          <RadioOption
            value="workspace"
            title="Whole workspace"
            description="Every table and document. Sealed bank numbers and AI requests are left out."
          />
          <RadioOption value="audit" title="Audit log" />
        </RadioGroup>
        {kind === "audit" ? (
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field label="From" error={backwards ? "This is after the last day." : null}>
              {(control) => <DatePicker {...control} value={from} onValueChange={setFrom} />}
            </Field>
            <Field label="To">
              {(control) => <DatePicker {...control} value={to} onValueChange={setTo} />}
            </Field>
          </div>
        ) : null}
        {request.error ? <InlineError message={enterpriseMessage(request.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function ExportRow({ item }: { item: WorkspaceExport }): React.JSX.Element {
  const status = STATUS[item.status];
  const download = useMutation({
    mutationFn: async (name: string) =>
      saveFile(name, await enterpriseApi.downloadExport(item.id, name)),
  });
  return (
    <li className="flex flex-col gap-2 py-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-1">
          <span className="text-base font-medium text-text">{title(item)}</span>
          <span className="text-sm text-text-2">
            Asked for {day(item.requested_at)}
            {item.status === "ready" && item.expires_at
              ? ` · kept until ${day(item.expires_at)}`
              : ""}
          </span>
        </div>
        <Badge tone={status.tone}>{status.label}</Badge>
      </div>
      {item.status === "failed" ? (
        <p className="text-sm text-text">{item.failure ?? "It could not be prepared."}</p>
      ) : null}
      {item.status === "ready" ? (
        <ul className="flex flex-col gap-1">
          {item.files.map((file) => (
            <li key={file.name} className="flex items-center justify-between gap-3">
              <span className="min-w-0 truncate text-sm text-text">
                {file.name}
                <span className="tabular-nums text-text-3"> · {sizeWords(file.bytes)}</span>
              </span>
              <Button
                size="compact"
                variant="ghost"
                aria-label={`Download ${file.name}`}
                pending={download.isPending && download.variables === file.name}
                onClick={() => download.mutate(file.name)}
              >
                <Download aria-hidden="true" />
                Download
              </Button>
            </li>
          ))}
        </ul>
      ) : null}
      {download.error ? <InlineError message={enterpriseMessage(download.error)} /> : null}
    </li>
  );
}

export function ExportsSection(): React.JSX.Element {
  const tenant = useActiveTenant();
  const opener = useOpener();
  const [asking, setAsking] = useState(false);
  const query = useQuery({
    queryKey: enterpriseKeys.exports(tenant),
    queryFn: ({ signal }) => enterpriseApi.exports({ signal }),
    retry: false,
    // Ask again only while the server is still working on one.
    refetchInterval: ({ state }) => (state.data?.items.some(exportPending) ? POLL_MS : false),
  });
  const items = query.data?.items ?? [];
  return (
    <Section
      title="Export"
      icon="package"
      action={
        <Button
          disabled={!query.data || items.some(exportPending)}
          onClick={() => {
            opener.remember();
            setAsking(true);
          }}
        >
          <Plus aria-hidden="true" />
          New export
        </Button>
      }
    >
      {query.isPending ? (
        <Loading label="Loading exports" />
      ) : !query.data ? (
        <LoadFailed what="your exports" onRetry={() => void query.refetch()} />
      ) : items.length === 0 ? (
        <p className="text-sm text-text-2">None yet</p>
      ) : (
        <ul aria-label="Exports" className={LIST}>
          {items.map((item) => (
            <ExportRow key={item.id} item={item} />
          ))}
        </ul>
      )}
      {asking && query.data ? (
        <RequestDialog
          keepDays={query.data.keep_days}
          onClose={() => setAsking(false)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </Section>
  );
}
