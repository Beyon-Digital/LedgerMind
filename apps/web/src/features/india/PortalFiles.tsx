//! Files for the e-invoice and e-way bill portals, made from issued documents.
//! They are files to check and upload by hand: nothing here talks to a portal,
//! files anything or records a number the portal gives. A document that lacks
//! something gives no file; what is missing is said in words.

import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { Download } from "@finops/ui/icons";
import {
  exportFileName,
  formatAmount,
  indiaTaxApi,
  taxExportProblems,
  type EWayBillConsignment,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  InlineError,
  SectionTitle,
} from "@finops/ui/primitives";

import { saveFile } from "../../lib/save-file";
import { queryError } from "../../lib/ui-hooks";
import type { BulkAction } from "../common/list";
import type { DocumentRow } from "../lists/api";
import {
  EMPTY_TRANSPORT,
  TransportFields,
  transportInput,
  transportProblem,
  type TransportForm,
} from "./TransportFields";
import { useIndia } from "./useIndia";

/** The payload is the file's exact text: its numbers must not be read and
 * written again. */
const savePayload = (name: string, payload: string) =>
  saveFile(name, new Blob([payload], { type: "application/json" }));

const EINVOICE = "e-invoice-to-check";
const EWAYBILL = "e-way-bill-to-check";

function Problems({ items }: { items: readonly string[] }): React.JSX.Element {
  return (
    <div role="alert" className="flex flex-col gap-2">
      <p className="text-sm font-medium text-text">No file yet. Fix these first:</p>
      <ul className="flex flex-col gap-2 text-sm text-text">
        {items.map((item) => (
          <li key={item}>{item}</li>
        ))}
      </ul>
    </div>
  );
}

const Checked = ({ name }: { name: string }) => (
  <p role="status" className="text-sm text-text">
    {name} saved to check. It is not filed.
  </p>
);

function EWayBillDialog({
  headerId,
  number,
  onClose,
}: {
  headerId: string;
  number: string;
  onClose: () => void;
}): React.JSX.Element {
  const [form, setForm] = useState<TransportForm>(EMPTY_TRANSPORT);
  const [touched, setTouched] = useState(false);
  const [problems, setProblems] = useState<string[]>([]);
  const [made, setMade] = useState<{ name: string; consignment?: EWayBillConsignment } | null>(
    null,
  );
  const problem = transportProblem(form);
  const make = useMutation({
    mutationFn: () => indiaTaxApi.eWayBill([headerId], transportInput(form)),
    onSuccess: (file) => {
      if (file.payload === null) {
        setProblems(taxExportProblems(file.refused));
        return;
      }
      const name = exportFileName(EWAYBILL, number);
      savePayload(name, file.payload);
      setMade({ name, consignment: file.consignments[0] });
    },
  });
  const submit = () => {
    setTouched(true);
    setProblems([]);
    if (!problem) make.mutate();
  };
  return (
    <Dialog open onOpenChange={(open) => (!open && !make.isPending ? onClose() : undefined)}>
      <DialogContent
        title="E-way bill file"
        description={number}
        footer={
          made ? (
            <DialogClose asChild>
              <Button variant="primary">Done</Button>
            </DialogClose>
          ) : (
            <>
              <DialogClose asChild>
                <Button disabled={make.isPending}>Cancel</Button>
              </DialogClose>
              <Button variant="primary" pending={make.isPending} onClick={submit}>
                Save file to check
              </Button>
            </>
          )
        }
      >
        {made ? (
          <div className="flex flex-col gap-2">
            <Checked name={made.name} />
            {made.consignment ? (
              <p className="text-sm tabular-nums text-text-2">
                Goods worth {formatAmount(made.consignment.value, "INR")}
                {made.consignment.below_threshold ? " · below the usual threshold" : ""}
              </p>
            ) : null}
          </div>
        ) : (
          <form
            noValidate
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              submit();
            }}
          >
            <TransportFields
              form={form}
              onChange={(patch) => setForm((prev) => ({ ...prev, ...patch }))}
              disabled={make.isPending}
            />
            {touched && problem ? <InlineError message={problem} /> : null}
            {problems.length > 0 ? <Problems items={problems} /> : null}
            {make.error ? <InlineError message={queryError(make.error)} /> : null}
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}

/** The two files of one issued document. */
export function PortalFiles({
  headerId,
  kind,
  number,
}: {
  headerId: string;
  kind: string;
  number: string;
}): React.JSX.Element | null {
  const { gst } = useIndia();
  const [transport, setTransport] = useState(false);
  const [problems, setProblems] = useState<string[]>([]);
  const [saved, setSaved] = useState<string | null>(null);
  const invoice = useMutation({
    mutationFn: () => indiaTaxApi.eInvoice(headerId),
    onMutate: () => {
      setProblems([]);
      setSaved(null);
    },
    onSuccess: (file) => {
      if (file.payload === null) {
        setProblems(taxExportProblems([file]));
        return;
      }
      const name = exportFileName(EINVOICE, number);
      savePayload(name, file.payload);
      setSaved(name);
    },
  });
  if (!gst || (kind !== "INVOICE" && kind !== "CREDIT_NOTE")) return null;
  return (
    <section aria-labelledby="portal-files" className="lm-no-print flex flex-col gap-3">
      <SectionTitle id="portal-files" icon="file">
        GST files to check
      </SectionTitle>
      <div className="flex flex-wrap gap-2">
        <Button pending={invoice.isPending} onClick={() => invoice.mutate()}>
          <Download aria-hidden="true" />
          E-invoice file
        </Button>
        {kind === "INVOICE" ? (
          <Button onClick={() => setTransport(true)}>
            <Download aria-hidden="true" />
            E-way bill file
          </Button>
        ) : null}
      </div>
      {saved ? <Checked name={saved} /> : null}
      {problems.length > 0 ? <Problems items={problems} /> : null}
      {invoice.error ? <InlineError message={queryError(invoice.error)} /> : null}
      {transport ? (
        <EWayBillDialog headerId={headerId} number={number} onClose={() => setTransport(false)} />
      ) : null}
    </section>
  );
}

const today = () => new Date().toISOString().slice(0, 10);
const NOT_SENT = "A file to check. Nothing is sent or filed.";

/** The same files for many documents, as actions of a list's selection. Empty
 * outside India. */
export function usePortalFileActions(): BulkAction<DocumentRow>[] {
  const { gst } = useIndia();
  const [form, setForm] = useState<TransportForm>(EMPTY_TRANSPORT);
  if (!gst) return [];
  const issued = (row: DocumentRow) => row.status === "ISSUED";
  return [
    {
      id: "e-invoice-file",
      label: "E-invoice file",
      done: "in the file",
      consequence: NOT_SENT,
      applies: (row) =>
        issued(row) && (row.document_kind === "INVOICE" || row.document_kind === "CREDIT_NOTE"),
      runBatch: async (rows) => {
        const batch = await indiaTaxApi.eInvoices(rows.map((row) => row.header_id));
        if (batch.payload !== null) savePayload(exportFileName(EINVOICE, today()), batch.payload);
        return batch.documents.map((document) => ({
          id: document.header_id,
          error: document.payload === null ? taxExportProblems([document]).join(" ") : null,
        }));
      },
    },
    {
      id: "e-way-bill-file",
      label: "E-way bill file",
      done: "in the file",
      consequence: `One vehicle for all of them. ${NOT_SENT}`,
      fields: (
        <TransportFields
          form={form}
          onChange={(patch) => setForm((prev) => ({ ...prev, ...patch }))}
        />
      ),
      missing: transportProblem(form),
      applies: (row) => issued(row) && row.document_kind === "INVOICE",
      runBatch: async (rows) => {
        const file = await indiaTaxApi.eWayBill(
          rows.map((row) => row.header_id),
          transportInput(form),
        );
        if (file.payload !== null) {
          savePayload(exportFileName(EWAYBILL, today()), file.payload);
          return rows.map((row) => ({ id: row.header_id, error: null }));
        }
        // One refused document refuses the whole file, so none is in it.
        const general = file.refused.find((refusal) => refusal.number === "");
        const others = file.refused.some((refusal) => refusal.number !== "");
        return rows.map((row) => {
          const own = file.refused.find((refusal) => refusal.number === row.document_number);
          const why = [general, own].filter((refusal) => refusal !== undefined);
          return {
            id: row.header_id,
            error:
              why.length > 0
                ? why.flatMap((refusal) => refusal.issues.map((i) => i.message)).join(" ")
                : others
                  ? "No file: another document needs fixing first."
                  : "No file was made.",
          };
        });
      },
    },
  ];
}
