//! `/app/setup/import`: books brought in from another product. Each import is
//! the files of one company on one date; it is opened to finish, read or undo.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  IMPORT_SOURCE_LABELS,
  IMPORT_STATE_LABELS,
  importBusy,
  migrationApi,
  type ImportSource,
  type ImportState,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Plus } from "@finops/ui/icons";
import {
  Badge,
  Button,
  DatePicker,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  Field,
  InlineError,
  RadioGroup,
  RadioOption,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { formatDate } from "../../lib/dates";
import { usePrimaryBook } from "../../lib/finance";
import { useOpener } from "../../lib/opener";
import { Link, navigate } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { PAGE } from "../setup/api";
import { LoadFailed, Loading, counted } from "../setup/parts";
import { importHref, importKeys, importMessage } from "./api";

export const STATE_TONES: Record<ImportState, "neutral" | "success"> = {
  open: "neutral",
  posting: "neutral",
  posted: "success",
  reversing: "neutral",
  reversed: "neutral",
  discarded: "neutral",
};

const day = (iso: string): string => formatDate(iso, { dateStyle: "medium" }) ?? iso;

function NewImport({
  onClose,
  onCloseFocus,
}: {
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const [source, setSource] = useState<ImportSource>("tally");
  const [date, setDate] = useState<string | null>(null);
  const [submitted, setSubmitted] = useState(false);
  const create = useMutation({
    mutationFn: () =>
      migrationApi.create(source, date!, { headers: { "x-book-id": book.data ?? "" } }),
    onSuccess: (made) => {
      client.setQueryData(importKeys.one(tenant, made.id), made);
      void client.invalidateQueries({ queryKey: importKeys.list(tenant) });
      navigate(importHref(made.id));
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !create.isPending && onClose()}>
      <DialogContent
        title="Import books"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={create.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={create.isPending}
              disabled={!book.data}
              onClick={() => {
                setSubmitted(true);
                if (date) create.mutate();
              }}
            >
              Continue
            </Button>
          </>
        }
      >
        <RadioGroup
          aria-label="Where the books are now"
          value={source}
          onValueChange={(next) => setSource(next as ImportSource)}
          disabled={create.isPending}
        >
          {(Object.keys(IMPORT_SOURCE_LABELS) as ImportSource[]).map((value) => (
            <RadioOption key={value} value={value} title={IMPORT_SOURCE_LABELS[value]} />
          ))}
        </RadioGroup>
        <Field
          label="Last day in the old books"
          required
          error={submitted && !date ? "Choose the last day." : null}
        >
          {(control) => <DatePicker {...control} value={date} onValueChange={setDate} />}
        </Field>
        {book.error || (book.isSuccess && !book.data) ? (
          <InlineError message="This workspace has no accounting book yet." />
        ) : null}
        {create.error ? <InlineError message={importMessage(create.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

export function ImportsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const opener = useOpener();
  const [starting, setStarting] = useState(false);
  const query = useQuery({
    queryKey: importKeys.list(tenant),
    queryFn: ({ signal }) => migrationApi.list({ signal }),
    refetchInterval: ({ state }) => (state.data?.some(importBusy) ? 5_000 : false),
  });
  const start = () => {
    opener.remember();
    setStarting(true);
  };
  return (
    <div className={PAGE}>
      <PageHeader
        title="Import books"
        actions={<HeaderAction icon={Plus} label="New import" primary onClick={start} />}
      />
      {query.isPending ? (
        <Loading label="Loading imports" />
      ) : query.error ? (
        <LoadFailed message={importMessage(query.error)} onRetry={() => void query.refetch()} />
      ) : query.data.length === 0 ? (
        <EmptyState
          icon="upload"
          message="Bring books in from Tally, Zoho Books, QuickBooks or a spreadsheet."
          action={
            <Button variant="primary" onClick={start}>
              New import
            </Button>
          }
        />
      ) : (
        <ul
          aria-label="Imports"
          className="m-0 flex list-none flex-col divide-y divide-border border-y border-border p-0"
        >
          {query.data.map((item) => (
            <li key={item.id}>
              <Link
                href={importHref(item.id)}
                className="flex min-h-11 items-center justify-between gap-4 py-3 no-underline"
              >
                <span className="flex min-w-0 flex-col gap-1">
                  <span className="text-base font-medium text-text">
                    {IMPORT_SOURCE_LABELS[item.source]}, up to {day(item.as_of_date)}
                  </span>
                  <span className="text-sm text-text-2">
                    {counted(item.files, "file")} · started {day(item.created_at)}
                  </span>
                </span>
                <Badge tone={STATE_TONES[item.state]}>{IMPORT_STATE_LABELS[item.state]}</Badge>
              </Link>
            </li>
          ))}
        </ul>
      )}
      {starting ? (
        <NewImport onClose={() => setStarting(false)} onCloseFocus={opener.restore} />
      ) : null}
    </div>
  );
}
