//! Records a filing the person made on the GST portal. The app sends nothing:
//! the number the portal gave and its acknowledgment are what is kept.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ApiError,
  gstReturnsApi,
  type GstPreparedReturn,
  type GstReturnRef,
} from "@finops/api-client";
import {
  Button,
  Checkbox,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  Label,
  Textarea,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { useActiveTenant } from "../../lib/ui-hooks";
import { isCalendarDate } from "../money-out/billEntry";
import { FORM_WORDS, gstKeys, gstMessage, monthsOf, periodWords } from "./api";
import { EvidenceField, type KeptDocument } from "./EvidenceField";

const ARN = /^[A-Z0-9]{15}$/;

export function FilingDialog({
  returnRef,
  detail,
  onClose,
  onCloseFocus,
}: {
  returnRef: GstReturnRef;
  detail: GstPreparedReturn;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("tax.return.mark_filed");
  const [arn, setArn] = useState("");
  const [filedOn, setFiledOn] = useState("");
  const [documents, setDocuments] = useState<KeptDocument[]>([]);
  const [elsewhere, setElsewhere] = useState(false);
  const [notes, setNotes] = useState("");
  const [touched, setTouched] = useState(false);

  // A GSTR-3B asks about its GSTR-1 only when that is not recorded here.
  const isSummary = returnRef.form === "GSTR3B";
  const months = monthsOf(returnRef.period_start, returnRef.period_months);
  const calendar = useQuery({
    queryKey: [
      ...gstKeys.calendar(tenant, returnRef.registration_id),
      returnRef.period_start,
      returnRef.period_months,
    ],
    enabled: isSummary,
    queryFn: ({ signal }) =>
      gstReturnsApi.calendar(
        {
          registration_id: returnRef.registration_id,
          from: `${months[0]}-01`,
          to: `${months.at(-1)}-28`,
        },
        { signal },
      ),
  });
  const sales = calendar.data?.registrations[0]?.returns.find(
    (entry) => entry.form === "GSTR1" && entry.period_start === returnRef.period_start,
  );

  const record = useMutation({
    mutationFn: () => {
      const input = {
        ...returnRef,
        version: detail.version.version,
        payload_digest: detail.version.payload_digest,
        arn: arn.trim(),
        filed_on: filedOn,
        evidence_ids: documents.map((entry) => entry.evidence_id),
        ...(isSummary && elsewhere ? { gstr1_filed_elsewhere: true } : {}),
        ...(notes.trim() ? { notes: notes.trim() } : {}),
      };
      return attempt.hold(input, (key) => gstReturnsApi.markFiled(input, key));
    },
    meta: { success: "Filing recorded" },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: gstKeys.all(tenant) });
      onClose();
    },
  });
  const refusedForSales =
    record.error instanceof ApiError && /gstr1_not_recorded/.test(record.error.message);
  const asks = isSummary && (refusedForSales || (calendar.isSuccess && !sales?.filing));
  const errors = {
    arn: ARN.test(arn.trim()) ? null : "Enter the 15 letters and digits of the ARN.",
    filedOn: isCalendarDate(filedOn) ? null : "Enter the date you filed it.",
    documents: documents.length > 0 ? null : "Attach the acknowledgment from the portal.",
    elsewhere: asks && !elsewhere ? "Confirm that GSTR-1 was filed." : null,
  };
  const submit = () => {
    setTouched(true);
    if (!Object.values(errors).some(Boolean)) record.mutate();
  };
  const busy = record.isPending;
  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent
        title="Record filing"
        description="LedgerMind does not file with the GST portal. This records a filing you made there."
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={busy}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={busy} onClick={submit}>
              Record filing
            </Button>
          </>
        }
      >
        <p className="text-sm text-text">
          <span className="font-medium">
            {FORM_WORDS[returnRef.form]} · {periodWords(returnRef)}
          </span>
          <span className="block text-text-2">
            Version {detail.version.version} ·{" "}
            <span className="font-mono">{detail.version.payload_digest.slice(0, 12)}</span>
          </span>
        </p>
        <Field
          label="Acknowledgment number (ARN)"
          required
          error={touched && errors.arn ? errors.arn : null}
        >
          {(control) => (
            <Input
              {...control}
              value={arn}
              maxLength={15}
              autoComplete="off"
              spellCheck={false}
              className="font-mono"
              disabled={busy}
              onChange={(event) => setArn(event.target.value.toUpperCase())}
            />
          )}
        </Field>
        <Field label="Filed on" required error={touched ? errors.filedOn : null}>
          {(control) => (
            <Input
              {...control}
              type="date"
              value={filedOn}
              disabled={busy}
              onChange={(event) => setFiledOn(event.target.value)}
            />
          )}
        </Field>
        <EvidenceField
          label="Acknowledgment"
          add="Attach the acknowledgment"
          documents={documents}
          onChange={setDocuments}
          disabled={busy}
          error={touched ? errors.documents : null}
        />
        {asks ? (
          <div className="flex flex-col gap-1">
            <div className="flex items-start gap-1">
              <Checkbox
                id="gstr1-elsewhere"
                checked={elsewhere}
                disabled={busy}
                onCheckedChange={(next) => setElsewhere(next === true)}
              />
              <Label htmlFor="gstr1-elsewhere" className="min-w-0 flex-1 py-2 font-normal">
                GSTR-1 for this period was filed outside LedgerMind
              </Label>
            </div>
            {touched && errors.elsewhere ? (
              <p role="alert" className="text-sm text-danger">
                {errors.elsewhere}
              </p>
            ) : null}
          </div>
        ) : null}
        <Field label="Notes">
          {(control) => (
            <Textarea
              {...control}
              value={notes}
              maxLength={1000}
              disabled={busy}
              onChange={(event) => setNotes(event.target.value)}
            />
          )}
        </Field>
        {record.isError ? <InlineError message={gstMessage(record.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}
