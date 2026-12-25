//! One bank rule: which lines it is for, where they go, and whether it may post
//! on its own. The lines it would match are beside it as it is typed.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { PageHeader } from "@finops/ui";
import {
  Button,
  ChoiceTiles,
  EntityPicker,
  Field,
  InlineError,
  Input,
  Label,
  SectionTitle,
  Select,
  Skeleton,
  Switch,
  type PickerItem,
} from "@finops/ui/primitives";

import { usePrimaryBook } from "../../../lib/finance";
import { stale, workspaceKeys } from "../../../lib/query";
import { navigate, useSearch } from "../../../lib/router";
import { queryError, useActiveTenant } from "../../../lib/ui-hooks";
import { listBankAccounts, searchAccounts, searchParties, suiteKeys } from "../../suite/api";
import { useTaxCodes } from "../CategorizeDialog";
import { EntryRefused } from "../entryWords";
import { send } from "../send";
import { listRules, ruleKeys, type BankRule, type Direction } from "./api";
import {
  AMOUNT_KINDS,
  autoApplyRefusal,
  emptyRule,
  formOf,
  hasErrors,
  previewCandidate,
  ruleErrors,
  rulePayload,
  TEXT_OPS,
  type RuleErrors,
  type RuleForm,
} from "./model";
import { BoughtFields } from "../../india/PurchaseCredit";
import { useIndia } from "../../india/useIndia";
import { RulePreview } from "./RulePreview";

const RULES = "/app/money/bank/rules";
const ANY = "any";
const NO_TAX = "none";

/** Which field a refusal is about, so it is said there. */
const FIELD_OF: ReadonlyArray<[RegExp, keyof RuleErrors]> = [
  [/rule_name/, "name"],
  [/rule_text/, "text"],
  [/rule_amount/, "min"],
  [/bank_account_not_active/, "bankAccount"],
  [/account_(not_active|is_the_bank_account)/, "account"],
  [/contact_not_active|(vendor|customer)_required_for_tax/, "contact"],
  [/tax_code_not_active/, "tax"],
  [/item_(not_active|or_code_not_both)|hsn_sac|sac_unknown|hsn_heading_unknown/, "bought"],
  [/party_role_required/, "contact"],
  [/auto_apply|capability:journal:adjust/, "autoApply"],
];

function RuleFields({
  form,
  set,
  errors,
}: {
  form: RuleForm;
  set: (patch: Partial<RuleForm>) => void;
  errors: RuleErrors;
}): React.JSX.Element {
  const book = usePrimaryBook();
  const banks = useQuery({
    queryKey: suiteKeys.bankAccounts(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listBankAccounts({ signal }),
  });
  const codes = useTaxCodes(form.contact != null);
  const india = useIndia();
  const incoming = form.direction === "IN";
  const refusal = autoApplyRefusal(form);
  // The server's own list, plus one the rule already names that is closed.
  const open = (banks.data ?? []).filter(
    (bank) => bank.status === "ACTIVE" || bank.bank_account_id === form.bankAccountId,
  );
  const taxOptions =
    form.taxCode && !codes.some((code) => code.value === form.taxCode)
      ? [{ value: form.taxCode, label: form.taxCode }, ...codes]
      : codes;

  return (
    <>
      <Field label="Name" required error={errors.name}>
        {(control) => (
          <Input
            {...control}
            value={form.name}
            maxLength={120}
            autoComplete="off"
            onChange={(event) => set({ name: event.target.value })}
          />
        )}
      </Field>

      <SectionTitle icon="search">When</SectionTitle>
      <ChoiceTiles<Direction>
        layout="bar"
        label="Direction"
        value={form.direction}
        // A vendor is no customer: the contact and its tax code go with it.
        onChange={(direction) => set({ direction, contact: null, taxCode: null })}
        options={[
          { value: "OUT", label: "Money out", icon: "money-out" },
          { value: "IN", label: "Money in", icon: "money-in" },
        ]}
      />
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
        <Field label="Text">
          {(control) => (
            <Select
              {...control}
              value={form.textOp}
              onValueChange={(value) => set({ textOp: value as RuleForm["textOp"] })}
              options={[...TEXT_OPS]}
            />
          )}
        </Field>
        <Field label="Text to look for" required error={errors.text} className="sm:col-span-2">
          {(control) => (
            <Input
              {...control}
              value={form.text}
              maxLength={255}
              autoComplete="off"
              onChange={(event) => set({ text: event.target.value })}
            />
          )}
        </Field>
      </div>
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
        <Field label="Amount">
          {(control) => (
            <Select
              {...control}
              value={form.amount}
              onValueChange={(value) => set({ amount: value as RuleForm["amount"] })}
              options={[...AMOUNT_KINDS]}
            />
          )}
        </Field>
        {form.amount === "ANY" ? null : (
          <Field
            label={form.amount === "RANGE" ? "From" : "Value"}
            required
            error={form.amount === "MAX" ? (errors.max ?? errors.min) : errors.min}
          >
            {(control) => (
              <Input
                {...control}
                inputMode="decimal"
                autoComplete="off"
                className="tabular-nums"
                value={form.amount === "MAX" ? form.max : form.min}
                onChange={(event) =>
                  set(
                    form.amount === "MAX"
                      ? { max: event.target.value }
                      : { min: event.target.value },
                  )
                }
              />
            )}
          </Field>
        )}
        {form.amount === "RANGE" ? (
          <Field label="To" required error={errors.max}>
            {(control) => (
              <Input
                {...control}
                inputMode="decimal"
                autoComplete="off"
                className="tabular-nums"
                value={form.max}
                onChange={(event) => set({ max: event.target.value })}
              />
            )}
          </Field>
        ) : null}
      </div>
      {open.length > 1 || form.bankAccountId ? (
        <Field label="Bank account" error={errors.bankAccount}>
          {(control) => (
            <Select
              {...control}
              value={form.bankAccountId ?? ANY}
              onValueChange={(value) => set({ bankAccountId: value === ANY ? null : value })}
              options={[
                { value: ANY, label: "Any account" },
                ...open.map((bank) => ({
                  value: bank.bank_account_id,
                  label: `${bank.display_name} · ${bank.currency}`,
                })),
              ]}
            />
          )}
        </Field>
      ) : null}

      <SectionTitle icon="accounting">Then</SectionTitle>
      <Field label="Account" required error={errors.account}>
        {(control) => (
          <EntityPicker<PickerItem>
            {...control}
            value={form.account}
            onChange={(account) => set({ account })}
            search={async (q, signal) => {
              const page = await searchAccounts(
                { q: q || undefined, limit: 25 },
                { signal },
                book.data,
              );
              return page.items
                .filter((a) => a.is_active)
                .map((a) => ({ id: a.id, label: a.account_name, detail: a.account_number }));
            }}
            placeholder="Choose an account"
            searchPlaceholder="Search accounts"
            emptyText="No accounts found"
          />
        )}
      </Field>
      <Field label={incoming ? "Customer" : "Vendor"} error={errors.contact}>
        {(control) => (
          <EntityPicker<PickerItem>
            {...control}
            value={form.contact}
            onChange={(contact) =>
              set(
                contact
                  ? { contact }
                  : { contact, taxCode: null, bought: { item: null, code: "" } },
              )
            }
            search={async (q, signal) => {
              const page = await searchParties(
                { role: incoming ? "CUSTOMER" : "VENDOR", q: q || undefined, limit: 25 },
                { signal },
              );
              return page.items.map((p) => ({ id: p.party_id, label: p.display_name }));
            }}
            placeholder="Optional"
            searchPlaceholder="Search contacts"
            emptyText="No contacts found"
            clearable
          />
        )}
      </Field>
      {form.contact && taxOptions.length > 0 ? (
        <Field label="Tax code" error={errors.tax}>
          {(control) => (
            <Select
              {...control}
              value={form.taxCode ?? NO_TAX}
              onValueChange={(value) => set({ taxCode: value === NO_TAX ? null : value })}
              options={[{ value: NO_TAX, label: "No tax" }, ...taxOptions]}
            />
          )}
        </Field>
      ) : null}
      {!incoming && form.contact && india.gst ? (
        <BoughtFields
          value={form.bought}
          onChange={(bought) => set({ bought })}
          error={errors.bought}
        />
      ) : null}
      <Field label="Memo">
        {(control) => (
          <Input
            {...control}
            value={form.memo}
            maxLength={255}
            autoComplete="off"
            onChange={(event) => set({ memo: event.target.value })}
          />
        )}
      </Field>
      <div className="flex flex-col gap-1">
        <div className="flex items-center justify-between gap-3">
          <Label htmlFor="rule-auto-apply">Post matching lines on its own</Label>
          <Switch
            id="rule-auto-apply"
            aria-describedby="rule-auto-apply-note"
            checked={form.autoApply && refusal === null}
            disabled={refusal !== null}
            onCheckedChange={(autoApply) => set({ autoApply })}
          />
        </div>
        <p
          id="rule-auto-apply-note"
          role={errors.autoApply ? "alert" : undefined}
          className={errors.autoApply ? "m-0 text-sm text-danger" : "m-0 text-sm text-text-2"}
        >
          {errors.autoApply ??
            refusal ??
            (form.autoApply
              ? "New lines post when a statement is imported, in the name of whoever saved this rule last."
              : null)}
        </p>
      </div>
    </>
  );
}

function Editor({
  saved: opened,
  start,
  onReload,
}: {
  /** The rule being changed; null for a new one. */
  saved: BankRule | null;
  start: RuleForm;
  /** Reads the rule again and starts over from it. */
  onReload?: () => void;
}): React.JSX.Element {
  // The version that was opened: a list refreshed in the background must not
  // let this save over someone else's change.
  const [saved] = useState(opened);
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const [form, setForm] = useState(start);
  const [submitted, setSubmitted] = useState(false);
  const [refused, setRefused] = useState<RuleErrors>({});
  const [attempt, setAttempt] = useState(() => globalThis.crypto.randomUUID());
  const save = useMutation({
    mutationFn: () => send("banking.rule.upsert", rulePayload(form, saved), null, attempt),
    meta: { success: "Rule saved" },
    onSuccess: () => {
      navigate(RULES);
      // The lines to review name their rule, so they are read again too.
      void queryClient.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) });
    },
    onError: (error) => {
      if (!(error instanceof EntryRefused)) return;
      // The server said no: the next try is judged afresh.
      setAttempt(globalThis.crypto.randomUUID());
      const field = FIELD_OF.find(([pattern]) => pattern.test(error.reason))?.[1];
      if (field) setRefused({ [field]: error.message });
    },
  });
  const set = (patch: Partial<RuleForm>) => {
    setForm((current) => ({ ...current, ...patch }));
    setRefused({});
    if (save.isError) save.reset();
  };
  const problems = ruleErrors(form);
  const errors = { ...(submitted ? problems : {}), ...refused };
  const changed = save.error instanceof EntryRefused && /VERSION_CONFLICT/.test(save.error.reason);
  const submit = () => {
    setSubmitted(true);
    if (hasErrors(problems) || save.isPending) return;
    save.mutate();
  };

  return (
    <div className="grid grid-cols-1 items-start gap-6 lg:grid-cols-2">
      <form
        noValidate
        aria-label="Bank rule"
        className="flex min-w-0 flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <RuleFields form={form} set={set} errors={errors} />
        {save.isError && !hasErrors(refused) ? (
          <InlineError
            message={
              changed ? "Someone changed this rule while you were editing." : queryError(save.error)
            }
            action={
              changed ? (
                <Button size="compact" onClick={onReload}>
                  Load the latest
                </Button>
              ) : undefined
            }
          />
        ) : null}
        <div className="flex justify-end gap-2">
          <Button disabled={save.isPending} onClick={() => navigate(RULES)}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" pending={save.isPending}>
            Save rule
          </Button>
        </div>
      </form>
      <RulePreview candidate={previewCandidate(form)} ruleId={saved?.rule_id ?? null} />
    </div>
  );
}

/** `mode` "edit" changes the rule in the address; "new" may start from one that
 * was turned off. */
export function RuleEditorPage({ mode }: { mode: "new" | "edit" }): React.JSX.Element {
  const tenant = useActiveTenant();
  const query = new URLSearchParams(useSearch());
  const id = query.get(mode === "edit" ? "rule" : "from");
  const status = mode === "edit" ? "ACTIVE" : "ARCHIVED";
  const rules = useQuery({
    queryKey: ruleKeys.list(tenant, status),
    staleTime: stale.feed,
    enabled: id !== null,
    queryFn: ({ signal }) => listRules(status, { signal }),
  });
  const rule = rules.data?.find((candidate) => candidate.rule_id === id) ?? null;
  const [reads, setReads] = useState(0);
  const fresh = mode === "new" && id === null;

  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-4">
      <PageHeader title={mode === "edit" ? "Edit rule" : "New rule"} />
      {fresh ? (
        <Editor saved={null} start={emptyRule()} />
      ) : rules.isError ? (
        <InlineError
          message={`Couldn’t load this rule. ${queryError(rules.error)}`}
          action={
            <Button size="compact" onClick={() => void rules.refetch()}>
              Try again
            </Button>
          }
        />
      ) : rules.isPending && id !== null ? (
        <div role="status" aria-label="Loading rule" className="flex flex-col gap-3">
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      ) : rule === null ? (
        <InlineError
          message="This rule was turned off or is no longer here."
          action={
            <Button size="compact" onClick={() => navigate(RULES)}>
              Bank rules
            </Button>
          }
        />
      ) : (
        <Editor
          key={`${rule.rule_id}:${reads}`}
          saved={mode === "edit" ? rule : null}
          start={formOf(rule)}
          onReload={() => void rules.refetch().then(() => setReads((count) => count + 1))}
        />
      )}
    </div>
  );
}
