//! Document numbers of one GSTIN. Each registration numbers its own invoices
//! and credit notes in a row, so a second one needs numbers that are not the
//! first's.

import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import {
  financeV2Api,
  gstReturnsApi,
  indiaTaxRefusal,
  type JsonRecord,
  type TaxRegistration,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { queryError } from "../../lib/ui-hooks";

const KINDS = [
  { kind: "INVOICE", label: "Invoices", word: "INV" },
  { kind: "CREDIT_NOTE", label: "Credit notes", word: "CN" },
] as const;
type Kind = (typeof KINDS)[number]["kind"];

/** GST allows 16 letters, digits, `/` and `-`; this leaves six for the number. */
const PREFIX_MAX = 10;
export function prefixProblem(prefix: string): string | null {
  if (!prefix) return "Enter what the numbers start with.";
  if (prefix.length > PREFIX_MAX) return `Use ${PREFIX_MAX} characters or fewer.`;
  return /^[A-Za-z0-9/-]+$/.test(prefix) ? null : "Use letters, digits, / and - only.";
}

export function NumberSeriesDialog({
  registration,
  onClose,
  onDone,
}: {
  registration: TaxRegistration;
  onClose: () => void;
  onDone: (words: string) => void;
}): React.JSX.Element {
  const state = registration.registration_number.slice(0, 2);
  const [prefixes, setPrefixes] = useState<Record<Kind, string>>({
    INVOICE: `INV-${state}-`,
    CREDIT_NOTE: `CN-${state}-`,
  });
  const [touched, setTouched] = useState(false);
  const upsert = useAttempt("commercial.document_series.upsert");
  const assign = useAttempt("tax.registration.assign_series");
  const twins = prefixes.INVOICE.trim().toUpperCase() === prefixes.CREDIT_NOTE.trim().toUpperCase();
  const problem = (kind: Kind) =>
    prefixProblem(prefixes[kind].trim()) ??
    (twins && kind === "CREDIT_NOTE" ? "Use a different start from invoices." : null);

  const save = useMutation({
    mutationFn: async () => {
      for (const { kind, label, word } of KINDS) {
        const spec = (is_active: boolean): JsonRecord => ({
          kind,
          code: `${word}-${registration.registration_number}`,
          label: `${label}, ${registration.registration_number}`,
          prefix: prefixes[kind].trim(),
          fiscal_profile: "STRICT",
          numbering_scope: "CONTINUOUS",
          next_number_start: 1,
          requires_approval: false,
          is_active,
        });
        const put = (payload: JsonRecord) =>
          upsert.run<{ series_id: string }>(payload, (key) =>
            financeV2Api.commandWithRecovery("commercial.document_series.upsert", payload, key),
          );
        // Off until it is this GSTIN's: a second series that is nobody's would
        // stop every GSTIN from issuing.
        const { series_id } = await put(spec(false));
        const input = { series_id, registration_id: registration.id };
        await assign.hold(input, (key) => gstReturnsApi.assignSeries(input, key));
        await put(spec(true));
      }
    },
    onSuccess: () => {
      onDone(`${registration.registration_number} has its own document numbers.`);
      onClose();
    },
  });
  const submit = () => {
    setTouched(true);
    if (KINDS.every(({ kind }) => !problem(kind))) save.mutate();
  };
  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent
        title="Document numbers"
        description={`For documents of ${registration.registration_number}.`}
        size="sm"
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={save.isPending} onClick={submit}>
              Save
            </Button>
          </>
        }
      >
        {KINDS.map(({ kind, label }) => (
          <Field
            key={kind}
            label={`${label} start with`}
            required
            help={
              prefixProblem(prefixes[kind].trim()) ? undefined : `First: ${prefixes[kind].trim()}1`
            }
            error={touched ? problem(kind) : null}
          >
            {(control) => (
              <Input
                {...control}
                value={prefixes[kind]}
                autoComplete="off"
                disabled={save.isPending}
                onChange={(event) =>
                  setPrefixes((held) => ({ ...held, [kind]: event.target.value }))
                }
              />
            )}
          </Field>
        ))}
        {save.isError ? (
          <InlineError
            message={
              indiaTaxRefusal(save.error instanceof Error ? save.error.message : null) ??
              queryError(save.error)
            }
          />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}
