//! One customer or vendor, in full: details, contact channels, addresses by
//! kind, tax numbers, default payment terms, roles and bank details. Every
//! section edits in a dialog over `commercial.party.update`; reads come from
//! `reads/commercial/get_party`, so the page shows exactly what is stored.

import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { PageHeader } from "@finops/ui";
import { Badge, Button, EmptyState, InlineError, Skeleton } from "@finops/ui/primitives";

import {
  getParty,
  listBeneficiaries,
  listPaymentTerms,
  suiteKeys,
  type PartyAddress,
  type PartyChannel,
  type PartyDuplicate,
  type PartyPatch,
  type PartyRecord,
  type PartyTaxIdentity,
} from "../suite/api";
import { AddPayeeDialog } from "../suite/AddPayeeDialog";
import { useCopilotRecord } from "../../app/copilot-context";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { Link } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  AddressDialog,
  ChannelDialog,
  DetailsDialog,
  RemoveDialog,
  TaxIdentityDialog,
  usePartyUpdate,
} from "./PartyDialogs";
import { DuplicateList, MergeDialog, recordHref } from "./PartyDuplicates";
import {
  ROLE_LABEL,
  addressLines,
  countryLabel,
  formatCreditLimit,
  groupAddresses,
  taxTreatmentLabel,
  termsLabel,
} from "./partyModel";

type Editor =
  | { kind: "details" }
  | { kind: "address"; address?: PartyAddress }
  | { kind: "channel"; channelKind: "EMAIL" | "PHONE"; channel?: PartyChannel }
  | { kind: "tax"; identity?: PartyTaxIdentity }
  | { kind: "bank" }
  | { kind: "merge"; other: PartyDuplicate }
  | { kind: "remove"; title: string; description: string; patch: PartyPatch };

function Section({
  id,
  title,
  actions,
  children,
}: {
  id: string;
  title: string;
  actions?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <section aria-labelledby={id} className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 id={id} className="m-0 text-xl font-semibold text-text">
          {title}
        </h2>
        <div className="flex flex-wrap gap-2">{actions}</div>
      </div>
      {children}
    </section>
  );
}

function Row({ children, actions }: { children: React.ReactNode; actions?: React.ReactNode }) {
  return (
    <li className="flex min-h-11 flex-wrap items-center justify-between gap-3 border-b border-border py-3 last:border-b-0">
      <div className="flex min-w-0 flex-col gap-1">{children}</div>
      {actions ? <div className="flex flex-wrap items-center gap-2">{actions}</div> : null}
    </li>
  );
}

function ReactivateButton({ party }: { party: PartyRecord }) {
  const update = usePartyUpdate(party);
  return (
    <Button
      variant="secondary"
      disabled={update.isPending}
      onClick={() => update.mutate({ status: "ACTIVE" })}
    >
      {update.isPending ? "Reactivating…" : "Reactivate"}
    </Button>
  );
}

export function PartyRecordPage({
  partyId,
  kind,
}: {
  partyId: string;
  kind: "CUSTOMER" | "VENDOR";
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [editor, setEditor] = useState<Editor | null>(null);
  const listHref = kind === "CUSTOMER" ? "/app/tools/customers" : "/app/tools/vendors";
  const listLabel = kind === "CUSTOMER" ? "Customers" : "Vendors";

  const party = useQuery({
    queryKey: suiteKeys.party(partyId),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getParty(partyId, { signal }),
  });
  const terms = useQuery({
    queryKey: suiteKeys.paymentTerms(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listPaymentTerms({ signal }),
  });
  const prefs = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const p = party.data;
  // Copilot can be asked about this contact once it has loaded (requirement 7.3).
  useCopilotRecord(p ? { kind: "party", id: partyId, label: p.display_name } : null);
  const wantsBank = Boolean(p && (p.roles.includes("VENDOR") || p.roles.includes("PAYEE")));
  const banks = useQuery({
    queryKey: suiteKeys.beneficiaries(partyId),
    staleTime: stale.accounts,
    enabled: wantsBank,
    queryFn: ({ signal }) => listBeneficiaries(partyId, { signal }),
  });
  const country =
    prefs.data?.country && /^[A-Z]{2}$/.test(prefs.data.country) ? prefs.data.country : "IN";
  const close = () => setEditor(null);
  const open = (e: Editor) => setEditor(e);

  const header = (
    <PageHeader
      title={p?.display_name ?? (party.error ? "Not found" : "Loading…")}
      subtitle={p ? p.roles.map((r) => ROLE_LABEL[r]).join(" · ") : undefined}
      actions={
        p && !p.merged_into ? (
          <div className="flex flex-wrap gap-2">
            {p.status === "INACTIVE" ? <ReactivateButton party={p} /> : null}
            <Button variant="secondary" onClick={() => open({ kind: "details" })}>
              Edit details
            </Button>
          </div>
        ) : undefined
      }
    />
  );

  const back = (
    <Link href={listHref} className="px-2 text-sm text-accent hover:underline">
      ← {listLabel}
    </Link>
  );

  if (party.isPending) {
    return (
      <div className="lm-page">
        {back}
        {header}
        <div role="status" aria-label="Loading record" className="flex flex-col gap-3">
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-24 w-full" />
          <Skeleton className="h-24 w-full" />
        </div>
      </div>
    );
  }
  if (party.error || !p) {
    return (
      <div className="lm-page">
        {back}
        {header}
        <InlineError
          message={queryError(party.error)}
          action={
            <Button size="compact" onClick={() => void party.refetch()}>
              Try again
            </Button>
          }
        />
      </div>
    );
  }

  const emails = p.channels.filter((c) => c.channel === "EMAIL");
  const phones = p.channels.filter((c) => c.channel === "PHONE");
  const groups = groupAddresses(p.addresses);

  return (
    <div className="lm-page">
      {back}
      {header}
      <div className="mt-6 flex max-w-reading flex-col gap-12 px-2">
        {p.merged_into ? (
          <p
            role="status"
            className="m-0 border border-border-strong p-4 text-sm text-text rounded-md"
          >
            This record was merged into{" "}
            <Link
              href={recordHref(kind, p.merged_into.party_id)}
              className="font-medium text-accent hover:underline"
            >
              {p.merged_into.display_name}
            </Link>
            . Open that record to make changes.
          </p>
        ) : null}

        {p.duplicates.length > 0 && !p.merged_into ? (
          <Section id="party-duplicates" title="Possible duplicates">
            <DuplicateList
              items={p.duplicates}
              kind={kind}
              action={(d) => (
                <Button
                  size="compact"
                  variant="secondary"
                  aria-label={`Merge ${d.display_name}`}
                  onClick={() => open({ kind: "merge", other: d })}
                >
                  Merge
                </Button>
              )}
            />
          </Section>
        ) : null}

        {p.merged_from.length > 0 ? (
          <p className="m-0 text-sm text-text-2">
            Merged into this record: {p.merged_from.map((m) => m.display_name).join(", ")}.
          </p>
        ) : null}

        {p.warnings.length > 0 ? (
          <ul
            aria-label="Things to check"
            className="m-0 flex list-none flex-col gap-2 border border-border-strong p-4 rounded-md"
          >
            {p.warnings.map((w) => (
              <li key={`${w.code}-${w.address_id ?? ""}`} className="text-sm text-text">
                <span className="font-medium">Check: </span>
                {w.message}
              </li>
            ))}
          </ul>
        ) : null}

        <Section id="party-summary" title="Summary">
          <dl className="m-0 grid gap-4 sm:grid-cols-2">
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Status</dt>
              <dd className="ml-0">
                <Badge tone={p.status === "ACTIVE" ? "success" : "neutral"}>
                  {p.status === "ACTIVE" ? "Active" : "Inactive"}
                </Badge>
              </dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Roles</dt>
              <dd className="ml-0 flex flex-wrap gap-2">
                {p.roles.map((r) => (
                  <Badge key={r}>{ROLE_LABEL[r]}</Badge>
                ))}
              </dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Payment terms</dt>
              <dd className="ml-0 text-sm text-text">
                {p.default_payment_terms ? termsLabel(p.default_payment_terms) : "No default"}
              </dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Tax treatment</dt>
              <dd className="ml-0 text-sm text-text">{taxTreatmentLabel(p.tax_treatment)}</dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Credit limit</dt>
              <dd className="ml-0 text-sm tabular-nums text-text">
                {p.credit_limit
                  ? formatCreditLimit(p.credit_limit, p.default_currency)
                  : "No limit"}
              </dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Default currency</dt>
              <dd className="ml-0 text-sm text-text">
                {p.default_currency ?? "Workspace currency"}
              </dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Notes</dt>
              <dd className="ml-0 whitespace-pre-wrap text-sm text-text">{p.notes || "None"}</dd>
            </div>
          </dl>
        </Section>

        <Section
          id="party-contacts"
          title="Contact"
          actions={
            <>
              <Button
                size="compact"
                variant="secondary"
                onClick={() => open({ kind: "channel", channelKind: "EMAIL" })}
              >
                Add email
              </Button>
              <Button
                size="compact"
                variant="secondary"
                onClick={() => open({ kind: "channel", channelKind: "PHONE" })}
              >
                Add phone
              </Button>
            </>
          }
        >
          {emails.length + phones.length === 0 ? (
            <EmptyState message="No email or phone yet." />
          ) : (
            <ul className="m-0 flex list-none flex-col p-0">
              {[...emails, ...phones].map((c) => (
                <Row
                  key={c.channel_id}
                  actions={
                    <>
                      <Button
                        size="compact"
                        variant="ghost"
                        aria-label={`Edit ${c.channel === "EMAIL" ? "email" : "phone"} ${c.channel_value}`}
                        onClick={() =>
                          open({
                            kind: "channel",
                            channelKind: c.channel === "PHONE" ? "PHONE" : "EMAIL",
                            channel: c,
                          })
                        }
                      >
                        Edit
                      </Button>
                      <Button
                        size="compact"
                        variant="ghost"
                        aria-label={`Remove ${c.channel === "EMAIL" ? "email" : "phone"} ${c.channel_value}`}
                        onClick={() =>
                          open({
                            kind: "remove",
                            title: `Remove ${c.channel === "EMAIL" ? "email address" : "phone number"}?`,
                            description: `${c.channel_value} is removed from this record. Documents already issued keep what they were sent to.`,
                            patch: { remove_channel_ids: [c.channel_id] },
                          })
                        }
                      >
                        Remove
                      </Button>
                    </>
                  }
                >
                  <span className="text-sm font-medium text-text">{c.channel_value}</span>
                  <span className="text-xs text-text-3">
                    {c.channel === "EMAIL" ? "Email" : "Phone"}
                    {c.is_primary ? " · Main" : ""}
                  </span>
                </Row>
              ))}
            </ul>
          )}
        </Section>

        <Section
          id="party-addresses"
          title="Addresses"
          actions={
            <Button size="compact" variant="secondary" onClick={() => open({ kind: "address" })}>
              Add address
            </Button>
          }
        >
          {groups.length === 0 ? (
            <EmptyState message="No addresses yet." />
          ) : (
            groups.map((g) => (
              <div key={g.kind} className="flex flex-col">
                <h3 className="m-0 text-sm font-medium text-text-2">{g.label}</h3>
                <ul className="m-0 flex list-none flex-col p-0">
                  {g.items.map((a) => (
                    <Row
                      key={a.address_id}
                      actions={
                        <>
                          <Button
                            size="compact"
                            variant="ghost"
                            aria-label={`Edit ${g.label.toLowerCase()} address ${a.line1}`}
                            onClick={() => open({ kind: "address", address: a })}
                          >
                            Edit
                          </Button>
                          <Button
                            size="compact"
                            variant="ghost"
                            aria-label={`Remove ${g.label.toLowerCase()} address ${a.line1}`}
                            onClick={() =>
                              open({
                                kind: "remove",
                                title: "Remove this address?",
                                description: `${a.line1} is removed from this record. Issued documents keep the address they were issued with.`,
                                patch: { remove_address_ids: [a.address_id] },
                              })
                            }
                          >
                            Remove
                          </Button>
                        </>
                      }
                    >
                      <div className="flex flex-col">
                        {addressLines(a).map((line, i) => (
                          <span
                            key={i}
                            className={
                              i === 0 ? "text-sm font-medium text-text" : "text-sm text-text-2"
                            }
                          >
                            {line}
                          </span>
                        ))}
                      </div>
                      {a.is_primary ? <span className="text-xs text-text-3">Primary</span> : null}
                    </Row>
                  ))}
                </ul>
              </div>
            ))
          )}
        </Section>

        <Section
          id="party-tax"
          title="Tax numbers"
          actions={
            <Button size="compact" variant="secondary" onClick={() => open({ kind: "tax" })}>
              Add tax number
            </Button>
          }
        >
          {p.tax_identities.length === 0 ? (
            <EmptyState message="No tax numbers yet." />
          ) : (
            <ul className="m-0 flex list-none flex-col p-0">
              {p.tax_identities.map((t) => (
                <Row
                  key={t.tax_identity_id}
                  actions={
                    <>
                      <Button
                        size="compact"
                        variant="ghost"
                        aria-label={`Edit ${t.identity_type} ${t.identity_value}`}
                        onClick={() => open({ kind: "tax", identity: t })}
                      >
                        Edit
                      </Button>
                      <Button
                        size="compact"
                        variant="ghost"
                        aria-label={`Remove ${t.identity_type} ${t.identity_value}`}
                        onClick={() =>
                          open({
                            kind: "remove",
                            title: "Remove this tax number?",
                            description: `${t.identity_value} is removed from this record. Issued documents keep the number they were issued with.`,
                            patch: {
                              remove_tax_identities: [
                                { jurisdiction: t.jurisdiction, identity_type: t.identity_type },
                              ],
                            },
                          })
                        }
                      >
                        Remove
                      </Button>
                    </>
                  }
                >
                  <span className="text-sm font-medium tabular-nums text-text">
                    {t.identity_value}
                  </span>
                  <span className="text-xs text-text-3">
                    {t.identity_type} · {countryLabel(t.jurisdiction)}
                    {t.state_name ? ` · Registered in ${t.state_name}` : ""}
                    {t.checksum_valid === false ? " · Check this number" : ""}
                  </span>
                </Row>
              ))}
            </ul>
          )}
        </Section>

        {wantsBank ? (
          <Section
            id="party-bank"
            title="Bank details"
            actions={
              <Button size="compact" variant="secondary" onClick={() => open({ kind: "bank" })}>
                Add bank details
              </Button>
            }
          >
            {banks.isPending ? (
              <Skeleton className="h-10 w-full" />
            ) : banks.error ? (
              <InlineError
                message={queryError(banks.error)}
                action={
                  <Button size="compact" onClick={() => void banks.refetch()}>
                    Try again
                  </Button>
                }
              />
            ) : (banks.data ?? []).length === 0 ? (
              <EmptyState message="No bank details yet. Payments to this party need one." />
            ) : (
              <ul className="m-0 flex list-none flex-col p-0">
                {(banks.data ?? []).map((b) => (
                  <Row key={b.beneficiary_id}>
                    <span className="text-sm font-medium text-text">{b.label}</span>
                    <span className="text-xs text-text-3">
                      <span className="tabular-nums">{b.account_display}</span> · {b.currency}
                    </span>
                  </Row>
                ))}
              </ul>
            )}
          </Section>
        ) : null}
      </div>

      {editor?.kind === "merge" ? (
        <MergeDialog
          party={p}
          other={editor.other}
          kind={kind}
          open
          onOpenChange={(o) => !o && close()}
        />
      ) : null}
      {editor?.kind === "remove" ? (
        <RemoveDialog
          party={p}
          title={editor.title}
          description={editor.description}
          patch={editor.patch}
          open
          onOpenChange={(o) => !o && close()}
        />
      ) : null}
      <DetailsDialog
        key={`details-${p.row_version}`}
        party={p}
        open={editor?.kind === "details"}
        onOpenChange={(o) => !o && close()}
        terms={terms.data ?? []}
      />
      <AddressDialog
        key={`address-${p.row_version}-${editor?.kind === "address" ? (editor.address?.address_id ?? "new") : ""}`}
        party={p}
        address={editor?.kind === "address" ? editor.address : undefined}
        open={editor?.kind === "address"}
        onOpenChange={(o) => !o && close()}
        defaultCountry={country}
      />
      <ChannelDialog
        key={`channel-${p.row_version}-${editor?.kind === "channel" ? `${editor.channelKind}-${editor.channel?.channel_id ?? "new"}` : ""}`}
        party={p}
        kind={editor?.kind === "channel" ? editor.channelKind : "EMAIL"}
        channel={editor?.kind === "channel" ? editor.channel : undefined}
        open={editor?.kind === "channel"}
        onOpenChange={(o) => !o && close()}
      />
      <TaxIdentityDialog
        key={`tax-${p.row_version}-${editor?.kind === "tax" ? (editor.identity?.tax_identity_id ?? "new") : ""}`}
        party={p}
        identity={editor?.kind === "tax" ? editor.identity : undefined}
        open={editor?.kind === "tax"}
        onOpenChange={(o) => !o && close()}
        defaultCountry={country}
      />
      <AddPayeeDialog
        open={editor?.kind === "bank"}
        onOpenChange={(o) => !o && close()}
        partyId={p.party_id}
        onAdded={() => {
          close();
          void client.invalidateQueries({ queryKey: suiteKeys.beneficiaries(p.party_id) });
        }}
      />
    </div>
  );
}
