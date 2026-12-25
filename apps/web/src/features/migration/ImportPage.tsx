//! `/app/setup/import/:id`: one import from its files to the books and, if need
//! be, back. Files are added and each checked by a person; the review says what
//! posting creates and what does not add up; approving it posts everything as
//! one batch, in the background; and a posted import can be undone.
//!
//! Expression brief
//! - Context: a bookkeeper moving a company over, once, with old figures beside
//!   them. A mistake here is in every report after.
//! - Personality: exact, plain, unhurried.
//! - Baseline: low. Peaks: the one next step, which carries the filled button.
//! - Guardrails: suggestions are called suggestions; states are words; posting
//!   and undoing are confirmed.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  IMPORT_ROLE_LABELS,
  IMPORT_SOURCE_LABELS,
  IMPORT_STATE_LABELS,
  importBusy,
  importEditable,
  migrationApi,
  type ClientImport,
  type ImportFile,
  type ImportFileRole,
  type ImportFormat,
  type ImportReview,
} from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { CircleDashed, FileUp, Trash2, Undo2 } from "@finops/ui/icons";
import {
  Badge,
  Button,
  CompletionHero,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  Field,
  FilePicker,
  InlineError,
  SectionTitle,
  Textarea,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { accountingApi } from "../../lib/accounting-api";
import { formatDate } from "../../lib/dates";
import { useOpener } from "../../lib/opener";
import { workspaceKeys } from "../../lib/query";
import { navigate, replace } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { OPENING_HREF, PAGE } from "../setup/api";
import { LoadFailed, Loading, counted } from "../setup/parts";
import { FileDialog } from "./FileDialog";
import { STATE_TONES } from "./ImportsPage";
import { Review } from "./Review";
import { IMPORTS_HREF, importKeys, importMessage, reviewMoved } from "./api";

const POLL_MS = 3_000;
const ACCEPT: Record<"masters" | "table", string> = {
  masters: ".xml,text/xml,application/xml",
  table:
    ".csv,.tsv,.txt,.xlsx,text/csv,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
};

function fileState(file: ImportFile): { label: string; tone: "neutral" | "success" | "danger" } {
  if (file.state === "waiting") return { label: "Being read", tone: "neutral" };
  if (file.state === "failed") return { label: "Could not be read", tone: "danger" };
  return file.confirmed
    ? { label: "Checked", tone: "success" }
    : { label: "Needs your check", tone: "neutral" };
}

function Words({ title, lines }: { title: string; lines: readonly string[] }) {
  if (lines.length === 0) return null;
  return (
    <Disclosure summary={title}>
      <ul className="m-0 flex list-none flex-col gap-1 p-0">
        {lines.map((line, index) => (
          <li key={index} className="text-sm text-text">
            {line}
          </li>
        ))}
      </ul>
    </Disclosure>
  );
}

function FileRow({
  file,
  editable,
  busy,
  onCheck,
  onRemove,
}: {
  file: ImportFile;
  editable: boolean;
  busy: boolean;
  onCheck: () => void;
  onRemove: () => void;
}): React.JSX.Element {
  const state = fileState(file);
  return (
    <li className="flex flex-col gap-2 py-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <span className="flex min-w-0 grow basis-1/2 flex-col gap-1">
          <span className="flex flex-wrap items-center gap-2 text-sm font-medium text-text">
            <span className="min-w-0 break-all">{file.name}</span>
            <Badge tone={state.tone}>{state.label}</Badge>
          </span>
          {file.state === "read" ? (
            <span className="text-sm tabular-nums text-text-2">{counted(file.rows, "row")}</span>
          ) : null}
        </span>
        {editable ? (
          <span className="flex items-center gap-2">
            {file.state === "read" ? (
              <Button
                size="compact"
                variant={file.confirmed ? "ghost" : "primary"}
                aria-label={`Check ${file.name}`}
                disabled={busy}
                onClick={onCheck}
              >
                {file.confirmed ? "Check again" : "Check"}
              </Button>
            ) : null}
            <Button
              variant="ghost"
              size="icon"
              aria-label={`Remove ${file.name}`}
              title="Remove"
              disabled={busy}
              onClick={onRemove}
            >
              <Trash2 aria-hidden="true" />
            </Button>
          </span>
        ) : null}
      </div>
      {file.state === "failed" ? (
        <InlineError message={file.problems.join(" ") || "This file could not be read."} />
      ) : (
        <Words
          title={`${counted(file.problems.length, "row")} could not be used`}
          lines={file.problems}
        />
      )}
      <Words title={`${counted(file.skipped.length, "row")} passed over`} lines={file.skipped} />
    </li>
  );
}

/** One kind of file: where to export it from, and those added so far. */
function FileGroup({
  item,
  format,
  editable,
  onChanged,
  onCheck,
}: {
  item: ClientImport;
  format: ImportFormat;
  editable: boolean;
  onChanged: (item: ClientImport) => void;
  onCheck: (file: ImportFile) => void;
}): React.JSX.Element | null {
  const files = item.files.filter((file) => file.role === format.role);
  const add = useMutation({
    mutationFn: async (chosen: File) => {
      const media = await accountingApi.uploadMedia(chosen);
      return migrationApi.addFile(item.id, media.id, format.role);
    },
    onSuccess: onChanged,
  });
  const remove = useMutation({
    mutationFn: (file: ImportFile) => migrationApi.removeFile(item.id, file.id),
    onSuccess: onChanged,
  });
  const label = IMPORT_ROLE_LABELS[format.role];
  // Nothing more can be added, so an empty group says nothing.
  if (!editable && files.length === 0) return null;
  return (
    <li className="flex flex-col gap-2 py-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 grow basis-1/2 flex-col gap-1">
          <h3 className="m-0 text-base font-medium text-text">{label}</h3>
          {editable ? <p className="text-sm text-text-2">{format.how}</p> : null}
          {editable && format.undocumented ? (
            <p className="text-sm text-text-2">Tally does not document: {format.undocumented}</p>
          ) : null}
        </div>
        {editable ? (
          <FilePicker
            label={add.isPending ? "Uploading…" : `Add ${label.toLowerCase()}`}
            icon={FileUp}
            accept={ACCEPT[format.role === "masters" ? "masters" : "table"]}
            disabled={add.isPending}
            onFiles={(chosen) => chosen[0] && add.mutate(chosen[0])}
          />
        ) : null}
      </div>
      {add.error ? <InlineError message={importMessage(add.error)} /> : null}
      {remove.error ? <InlineError message={importMessage(remove.error)} /> : null}
      {files.length > 0 ? (
        <ul
          aria-label={`${label} files`}
          className="m-0 flex list-none flex-col divide-y divide-border border-t border-border p-0"
        >
          {files.map((file) => (
            <FileRow
              key={file.id}
              file={file}
              editable={editable}
              busy={remove.isPending}
              onCheck={() => onCheck(file)}
              onRemove={() => remove.mutate(file)}
            />
          ))}
        </ul>
      ) : null}
    </li>
  );
}

function PostDialog({
  item,
  review,
  onPosted,
  onMoved,
  onClose,
  onCloseFocus,
}: {
  item: ClientImport;
  review: ImportReview;
  onPosted: (item: ClientImport) => void;
  /** The plan is no longer the one on screen. */
  onMoved: () => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const post = useMutation({
    mutationFn: () => migrationApi.post(item.id, review.digest),
    onSuccess: (posted) => {
      onPosted(posted);
      onClose();
    },
    onError: (error) => {
      if (reviewMoved(error)) onMoved();
    },
  });
  const moved = reviewMoved(post.error);
  return (
    <Dialog open onOpenChange={(open) => !open && !post.isPending && onClose()}>
      <DialogContent
        title="Post these books?"
        description={`${counted(review.accounts.new, "account")}, ${counted(review.contacts.new, "contact")}, ${counted(review.open_invoices, "invoice")} and ${counted(review.open_bills, "bill")} are created, with one opening journal. It can be undone while nothing has been paid.`}
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={post.isPending}>{moved ? "Review again" : "Cancel"}</Button>
            </DialogClose>
            {moved ? null : (
              <Button variant="primary" pending={post.isPending} onClick={() => post.mutate()}>
                Approve and post
              </Button>
            )}
          </>
        }
      >
        {post.error ? <InlineError message={importMessage(post.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function UndoDialog({
  item,
  onUndoing,
  onClose,
  onCloseFocus,
}: {
  item: ClientImport;
  onUndoing: (item: ClientImport) => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const [reason, setReason] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const undo = useMutation({
    mutationFn: () => migrationApi.reverse(item.id, reason.trim()),
    onSuccess: (reversing) => {
      onUndoing(reversing);
      onClose();
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !undo.isPending && onClose()}>
      <DialogContent
        title="Undo this import?"
        description="Every balance, invoice and bill it brought is taken out. The accounts and contacts stay, with nothing on them."
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={undo.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="destructive-confirm"
              pending={undo.isPending}
              onClick={() => {
                setSubmitted(true);
                if (reason.trim()) undo.mutate();
              }}
            >
              Undo import
            </Button>
          </>
        }
      >
        <Field label="Reason" required error={submitted && !reason.trim() ? "Say why." : null}>
          {(control) => (
            <Textarea
              {...control}
              value={reason}
              maxLength={500}
              onChange={(event) => setReason(event.target.value)}
            />
          )}
        </Field>
        {undo.error ? <InlineError message={importMessage(undo.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function DiscardDialog({
  item,
  onClose,
  onCloseFocus,
}: {
  item: ClientImport;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const discard = useMutation({
    meta: { success: "Import discarded" },
    mutationFn: () => migrationApi.discard(item.id),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: importKeys.all(tenant) });
      replace(IMPORTS_HREF);
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !discard.isPending && onClose()}>
      <DialogContent
        title="Discard this import?"
        description="Its files and your choices are dropped. Nothing in the books changes."
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={discard.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="destructive-confirm"
              pending={discard.isPending}
              onClick={() => discard.mutate()}
            >
              Discard
            </Button>
          </>
        }
      >
        {discard.error ? <InlineError message={importMessage(discard.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function Workspace({
  item,
  formats,
}: {
  item: ClientImport;
  formats: readonly ImportFormat[];
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const opener = useOpener();
  const [checking, setChecking] = useState<string | null>(null);
  const [open, setOpen] = useState<"post" | "undo" | "discard" | null>(null);
  const editable = importEditable(item);
  const key = importKeys.one(tenant, item.id);
  const reviewKey = importKeys.review(tenant, item.id);
  /** A changed file changes the plan, so the review is worked out again. */
  const changed = (next: ClientImport) => {
    client.setQueryData(key, next);
    client.removeQueries({ queryKey: reviewKey });
    void client.invalidateQueries({ queryKey: importKeys.list(tenant) });
  };
  const waiting = item.files.some((file) => file.state === "waiting");
  const unchecked = item.files.filter((file) => file.state === "read" && !file.confirmed).length;
  const checked = item.files.filter((file) => file.state === "read" && file.confirmed).length;
  const reviewable = editable && checked > 0 && !waiting;
  const review = useQuery({
    queryKey: [...reviewKey, "plan"],
    queryFn: ({ signal }) => migrationApi.review(item.id, { signal }),
    enabled: reviewable,
  });
  const show = (next: NonNullable<typeof open>) => {
    opener.remember();
    setOpen(next);
  };
  const file = item.files.find((candidate) => candidate.id === checking);
  const groups: readonly ImportFormat[] = formats.length
    ? formats
    : ([...new Set(item.files.map((f) => f.role))] as ImportFileRole[]).map((role) => ({
        role,
        how: "",
        documented: false,
        fields: [],
      }));

  return (
    <div className="flex max-w-reading flex-col gap-8">
      <PageHeader
        title={`${IMPORT_SOURCE_LABELS[item.source]} import`}
        subtitle={`Up to ${formatDate(item.as_of_date, { dateStyle: "medium" }) ?? item.as_of_date}`}
        actions={
          item.state === "posted" ? (
            <HeaderAction icon={Undo2} label="Undo import" onClick={() => show("undo")} />
          ) : editable ? (
            <HeaderAction icon={Trash2} label="Discard import" onClick={() => show("discard")} />
          ) : null
        }
      />
      {item.state === "posting" || item.state === "reversing" ? (
        <div role="status" className="flex flex-col gap-3">
          <p className="flex items-center gap-2 text-base font-medium text-text">
            <CircleDashed aria-hidden="true" className="size-5 shrink-0 stroke-icon" />
            {item.state === "posting" ? "Posting the books" : "Undoing the import"}
          </p>
          <p className="text-sm text-text-2">You can leave this page. It carries on.</p>
        </div>
      ) : item.state === "posted" ? (
        <CompletionHero
          title="Books posted"
          detail="As one opening batch"
          primary={
            <Button variant="primary" onClick={() => navigate(OPENING_HREF)}>
              See opening balances
            </Button>
          }
          secondary={<Button onClick={() => show("undo")}>Undo import</Button>}
        />
      ) : (
        <p className="m-0">
          <Badge tone={STATE_TONES[item.state]}>{IMPORT_STATE_LABELS[item.state]}</Badge>
        </p>
      )}
      {item.problem ? (
        <InlineError
          message={`${item.state === "posted" ? "It was not undone." : "Nothing was posted."} ${item.problem}`}
        />
      ) : null}

      {item.state === "discarded" ? null : (
        <section aria-labelledby="import-files" className="flex flex-col gap-3">
          <SectionTitle id="import-files" icon="file">
            Files
          </SectionTitle>
          {editable ? (
            <p className="text-sm text-text-2">
              How each file was read is our suggestion. A file counts only once you have checked it.
            </p>
          ) : null}
          <ul
            aria-label="Files to bring"
            className="m-0 flex list-none flex-col divide-y divide-border border-y border-border p-0"
          >
            {groups.map((format) => (
              <FileGroup
                key={format.role}
                item={item}
                format={format}
                editable={editable}
                onChanged={changed}
                onCheck={(target) => {
                  opener.remember();
                  setChecking(target.id);
                }}
              />
            ))}
          </ul>
        </section>
      )}

      {editable ? (
        <section aria-labelledby="import-review" className="flex flex-col gap-4">
          <SectionTitle id="import-review" icon="audit">
            Review
          </SectionTitle>
          {!reviewable ? (
            <p role="status" className="text-sm text-text-2">
              {waiting
                ? "The files are being read"
                : unchecked > 0
                  ? `Check ${counted(unchecked, "file")} to see the review`
                  : "Add a file to see the review"}
            </p>
          ) : (
            <>
              {unchecked > 0 ? (
                <p role="status" className="text-sm font-medium text-text">
                  {counted(unchecked, "file")} not counted until you check{" "}
                  {unchecked === 1 ? "it" : "them"}
                </p>
              ) : null}
              <Review
                importId={item.id}
                query={review}
                onChosen={(next) => client.setQueryData([...reviewKey, "plan"], next)}
              />
              <div>
                <Button
                  variant="primary"
                  disabled={!review.data?.can_post || review.isFetching}
                  onClick={() => show("post")}
                >
                  Approve and post
                </Button>
              </div>
            </>
          )}
        </section>
      ) : null}

      {file ? (
        <FileDialog
          key={file.id}
          importId={item.id}
          file={file}
          onSaved={changed}
          onClose={() => setChecking(null)}
          onCloseFocus={opener.restore}
        />
      ) : null}
      {open === "post" && review.data ? (
        <PostDialog
          item={item}
          review={review.data}
          onPosted={changed}
          onMoved={() => void review.refetch()}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : open === "undo" ? (
        <UndoDialog
          item={item}
          onUndoing={changed}
          onClose={() => setOpen(null)}
          onCloseFocus={opener.restore}
        />
      ) : open === "discard" ? (
        <DiscardDialog item={item} onClose={() => setOpen(null)} onCloseFocus={opener.restore} />
      ) : null}
    </div>
  );
}

export function ImportPage({ importId }: { importId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const query = useQuery({
    queryKey: importKeys.one(tenant, importId),
    queryFn: async ({ signal }) => {
      const before = client.getQueryData<ClientImport>(importKeys.one(tenant, importId));
      const item = await migrationApi.read(importId, { signal });
      // Posting or undoing finished: every figure in the app may have moved.
      if (before && importBusy(before) && before.state !== item.state)
        void client.invalidateQueries({
          queryKey: workspaceKeys.tenant(tenant),
          predicate: ({ queryKey }) => !queryKey.includes("imports"),
        });
      return item;
    },
    // The server reads, posts and undoes in the background.
    refetchInterval: ({ state }) => (state.data && importBusy(state.data) ? POLL_MS : false),
  });
  const formats = useQuery({
    queryKey: importKeys.formats(tenant),
    queryFn: ({ signal }) => migrationApi.formats({ signal }),
    staleTime: Infinity,
  });
  if (query.isPending || formats.isPending)
    return (
      <div className={PAGE}>
        <PageHeader title="Import" />
        <Loading label="Loading the import" />
      </div>
    );
  if (query.error)
    return (
      <div className={PAGE}>
        <PageHeader title="Import" />
        <LoadFailed message={importMessage(query.error)} onRetry={() => void query.refetch()} />
      </div>
    );
  return (
    <div className={PAGE}>
      <Workspace
        item={query.data}
        formats={
          formats.data?.find((candidate) => candidate.source === query.data.source)?.files ?? []
        }
      />
      {formats.error ? (
        <LoadFailed
          message="Couldn’t load the list of files to bring."
          onRetry={() => void formats.refetch()}
        />
      ) : null}
    </div>
  );
}
