//! Apply one change to several parties at once. The person sees how many
//! records it touches; a record someone else changed meanwhile is skipped and
//! reported, and the rest still apply.

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Select,
} from "@finops/ui/primitives";

import {
  bulkUpdateParties,
  listPaymentTerms,
  newAttemptKey,
  suiteKeys,
  type BulkPatch,
  type BulkResult,
  type PartyRole,
  type TaxTreatment,
} from "../suite/api";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { CURRENCIES, ROLES, ROLE_LABEL, TAX_TREATMENTS, termsLabel } from "./partyModel";

const KEEP = "__keep";

/** The patch for the chosen values; an unchanged control sends nothing. */
export function bulkPatch(v: {
  status: string;
  addRole: string;
  removeRole: string;
  terms: string;
  currency: string;
  treatment: string;
}): BulkPatch {
  const patch: BulkPatch = {};
  if (v.status !== KEEP) patch.status = v.status as "ACTIVE" | "INACTIVE";
  if (v.addRole !== KEEP) patch.add_roles = [v.addRole as PartyRole];
  if (v.removeRole !== KEEP) patch.remove_roles = [v.removeRole as PartyRole];
  if (v.terms !== KEEP) patch.default_payment_terms_id = v.terms;
  if (v.currency !== KEEP) patch.default_currency = v.currency;
  if (v.treatment !== KEEP) patch.tax_treatment = v.treatment as TaxTreatment;
  return patch;
}

export function PartyBulkDialog({
  parties,
  open,
  onOpenChange,
}: {
  parties: ReadonlyArray<{ party_id: string; row_version: number }>;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  const terms = useQuery({
    queryKey: suiteKeys.paymentTerms(),
    staleTime: stale.accounts,
    enabled: open,
    queryFn: ({ signal }) => listPaymentTerms({ signal }),
  });
  const [status, setStatus] = useState(KEEP);
  const [addRole, setAddRole] = useState(KEEP);
  const [removeRole, setRemoveRole] = useState(KEEP);
  const [termsId, setTermsId] = useState(KEEP);
  const [currency, setCurrency] = useState(KEEP);
  const [treatment, setTreatment] = useState(KEEP);
  const [result, setResult] = useState<BulkResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const attempt = useRef(newAttemptKey("party-bulk"));

  const patch = bulkPatch({ status, addRole, removeRole, terms: termsId, currency, treatment });
  const nothing = Object.keys(patch).length === 0;

  const run = useMutation({
    mutationFn: () => bulkUpdateParties(parties, patch, attempt.current),
    onSuccess: async (r) => {
      await Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.contacts(tenant) }),
        client.invalidateQueries({ queryKey: suiteKeys.root() }),
      ]);
      setResult(r);
    },
    onError: (reason) =>
      setError(reason instanceof Error ? reason.message : "The change did not complete."),
  });

  const keepOption = { value: KEEP, label: "No change" };
  const n = parties.length;
  return (
    <Dialog open={open} onOpenChange={(next) => (run.isPending ? undefined : onOpenChange(next))}>
      {open ? (
        <DialogContent
          title={`Edit ${n} ${n === 1 ? "record" : "records"}`}
          description="Choose what to change. Anything left on No change stays as it is."
          footer={
            result ? (
              <Button variant="primary" onClick={() => onOpenChange(false)}>
                Done
              </Button>
            ) : (
              <>
                <DialogClose asChild>
                  <Button variant="secondary" disabled={run.isPending}>
                    Cancel
                  </Button>
                </DialogClose>
                <Button
                  variant="primary"
                  disabled={run.isPending || nothing}
                  onClick={() => {
                    setError(null);
                    run.mutate();
                  }}
                >
                  {run.isPending ? "Saving…" : `Change ${n} ${n === 1 ? "record" : "records"}`}
                </Button>
              </>
            )
          }
        >
          {result ? (
            <div role="status" className="flex flex-col gap-2 text-base text-text">
              <p className="m-0">
                Changed <span className="tabular-nums">{result.updated.length}</span>{" "}
                {result.updated.length === 1 ? "record" : "records"}.
              </p>
              {result.skipped.length > 0 ? (
                <p className="m-0 text-sm text-text-2">
                  <span className="tabular-nums">{result.skipped.length}</span> skipped because they
                  changed since you opened the list. Reload and try those again.
                </p>
              ) : null}
            </div>
          ) : (
            <div className="flex flex-col gap-4">
              <Field label="Status">
                {(c) => (
                  <Select
                    id={c.id}
                    value={status}
                    onValueChange={setStatus}
                    options={[
                      keepOption,
                      { value: "ACTIVE", label: "Active" },
                      { value: "INACTIVE", label: "Inactive" },
                    ]}
                  />
                )}
              </Field>
              <div className="grid gap-4 sm:grid-cols-2">
                <Field label="Add role">
                  {(c) => (
                    <Select
                      id={c.id}
                      value={addRole}
                      onValueChange={setAddRole}
                      options={[
                        keepOption,
                        ...ROLES.map((r) => ({ value: r, label: ROLE_LABEL[r] })),
                      ]}
                    />
                  )}
                </Field>
                <Field label="Remove role">
                  {(c) => (
                    <Select
                      id={c.id}
                      value={removeRole}
                      onValueChange={setRemoveRole}
                      options={[
                        keepOption,
                        ...ROLES.map((r) => ({ value: r, label: ROLE_LABEL[r] })),
                      ]}
                    />
                  )}
                </Field>
              </div>
              <Field label="Payment terms">
                {(c) => (
                  <Select
                    id={c.id}
                    value={termsId}
                    onValueChange={setTermsId}
                    options={[
                      keepOption,
                      ...(terms.data ?? []).map((t) => ({
                        value: t.payment_terms_id,
                        label: termsLabel(t),
                      })),
                    ]}
                  />
                )}
              </Field>
              <div className="grid gap-4 sm:grid-cols-2">
                <Field label="Default currency">
                  {(c) => (
                    <Select
                      id={c.id}
                      value={currency}
                      onValueChange={setCurrency}
                      options={[
                        keepOption,
                        ...CURRENCIES.map((code) => ({ value: code, label: code })),
                      ]}
                    />
                  )}
                </Field>
                <Field label="Tax treatment">
                  {(c) => (
                    <Select
                      id={c.id}
                      value={treatment}
                      onValueChange={setTreatment}
                      options={[
                        keepOption,
                        ...TAX_TREATMENTS.map((t) => ({ value: t.value, label: t.label })),
                      ]}
                    />
                  )}
                </Field>
              </div>
              {error ? <InlineError message={error} /> : null}
            </div>
          )}
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
