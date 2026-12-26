//! One customer or vendor, in full: a summary (status, roles, terms, tax
//! treatment), then Transactions and Details tabs. Details holds contact
//! channels, addresses by kind, tax numbers and bank details. Every section
//! edits in a dialog over `commercial.party.update`; reads come from
//! `reads/commercial/get_party`, so the page shows exactly what is stored.

import { useState } from "react";
import { Pencil, Plus, RotateCcw } from "@finops/ui/icons";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { PageHeader } from "@finops/ui";
import type { IconName } from "@finops/icons";
import {
  Badge,
  Button,
  EmptyState,
  IconChip,
  InlineError,
  SectionTitle,
  Skeleton,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "@finops/ui/primitives";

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
import { HeaderAction } from "../../app/HeaderAction";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { Link } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { IconFact } from "../inventory/IconFact";
import {
  AddressDialog,
  ChannelDialog,
  DetailsDialog,
  RemoveDialog,
  TaxIdentityDialog,
  usePartyUpdate,
} from "./PartyDialogs";
import { DuplicateList, MergeDialog, recordHref } from "./PartyDuplicates";
import { PartyTransactions } from "./PartyTransactions";
import { PartyWithholding } from "./PartyWithholding";
import {
  ADDRESS_ICON,
  ROLE_LABEL,
  addressLines,
  countryLabel,
  groupAddresses,
  taxTreatmentLabel,
  termsLabel,
} from "./partyModel";
import { formatMoney } from "@finops/api-client";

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
  icon,
  title,
  actions,
  children,
}: {
  id: string;
  icon: IconName;
  title: string;
  actions?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <section aria-labelledby={id} className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SectionTitle id={id} icon={icon}>
          {title}
        </SectionTitle>
        <div className="flex flex-wrap gap-2">{actions}</div>
      </div>
      {children}
    </section>
  );
}

function Row({
  icon,
  children,
  actions,
}: {
  /** What this line is; left out where the heading above already shows it. */
  icon?: IconName;
  children: React.ReactNode;
  actions?: React.ReactNode;
}) {
  return (
    <li className="flex min-h-11 flex-wrap items-center justify-between gap-3 border-b border-border py-3 last:border-b-0">
      <div className="flex min-w-0 items-center gap-3">
        {icon ? <IconChip icon={icon} size="sm" /> : null}
        <div className="flex min-w-0 flex-col gap-1">{children}</div>
      </div>
      {actions ? <div className="flex flex-wrap items-center gap-2">{actions}</div> : null}
    </li>
  );
}

function ReactivateButton({ party }: { party: PartyRecord }) {
  const update = usePartyUpdate(party);
  return (
    <HeaderAction
      icon={RotateCcw}
      label={update.isPending ? "Reactivating…" : "Reactivate"}
      disabled={update.isPending}
      onClick={() => update.mutate({ status: "ACTIVE" })}
    />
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
      title={
        p?.display_name ?? (party.error ? "Not found" : kind === "CUSTOMER" ? "Customer" : "Vendor")
      }
      actions={
        p && !p.merged_into ? (
          <>
            {p.status === "INACTIVE" ? <ReactivateButton party={p} /> : null}
            <HeaderAction
              icon={Pencil}
              label="Edit details"
              onClick={() => open({ kind: "details" })}
            />
          </>
        ) : undefined
      }
    />
  );

  if (party.isPending) {
    return (
      <div className="lm-page">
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
      {header}
      <div className="mt-6 flex max-w-reading flex-col gap-8 px-2">
        {p.merged_into ? (
          <p
            role="status"
            className="m-0 border border-border-strong p-4 text-sm text-text rounded-card"
          >
            Merged into{" "}
            <Link
              href={recordHref(kind, p.merged_into.party_id)}
              className="font-medium text-accent hover:underline"
            >
              {p.merged_into.display_name}
            </Link>
          </p>
        ) : null}

        {p.duplicates.length > 0 && !p.merged_into ? (
          <Section id="party-duplicates" icon="copy" title="Possible duplicates">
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
            className="m-0 flex list-none flex-col gap-2 border border-border-strong p-4 rounded-card"
          >
            {p.warnings.map((w) => (
              <li
                key={`${w.code}-${w.address_id ?? ""}`}
                className="flex items-center gap-3 text-sm text-text"
              >
                <IconChip icon="warning" size="sm" tone="muted" />
                <span>
                  <span className="font-medium">Check: </span>
                  {w.message}
                </span>
              </li>
            ))}
          </ul>
        ) : null}

        <section aria-label="Summary">
          <dl className="m-0 grid gap-4 sm:grid-cols-2">
            <IconFact icon="check" label="Status">
              <Badge tone={p.status === "ACTIVE" ? "success" : "neutral"}>
                {p.status === "ACTIVE" ? "Active" : "Inactive"}
              </Badge>
            </IconFact>
            <IconFact icon="users" label="Roles" valueClassName="flex flex-wrap gap-2">
              {p.roles.map((r) => (
                <Badge key={r}>{ROLE_LABEL[r]}</Badge>
              ))}
            </IconFact>
            <IconFact icon="calendar" label="Payment terms">
              {p.default_payment_terms ? termsLabel(p.default_payment_terms) : "No default"}
            </IconFact>
            <IconFact icon="tax" label="Tax treatment">
              {taxTreatmentLabel(p.tax_treatment)}
            </IconFact>
            <IconFact
              icon="shield"
              label="Credit limit"
              valueClassName="text-sm tabular-nums text-text"
            >
              {p.credit_limit ? formatMoney(p.credit_limit, p.default_currency) : "No limit"}
            </IconFact>
            <IconFact icon="money" label="Default currency">
              {p.default_currency ?? "Workspace currency"}
            </IconFact>
            <IconFact
              icon="document"
              label="Notes"
              valueClassName="whitespace-pre-wrap text-sm text-text"
            >
              {p.notes || "None"}
            </IconFact>
          </dl>
        </section>

        <Tabs defaultValue="transactions" className="flex flex-col gap-6">
          <TabsList aria-label="Record">
            <TabsTrigger value="transactions">Transactions</TabsTrigger>
            <TabsTrigger value="details">Details</TabsTrigger>
          </TabsList>
          <TabsContent value="transactions">
            <PartyTransactions partyId={p.party_id} />
          </TabsContent>
          <TabsContent value="details" className="gap-8">
            <Section
              id="party-contacts"
              icon="message"
              title="Contact"
              actions={
                <>
                  <Button
                    size="compact"
                    variant="secondary"
                    onClick={() => open({ kind: "channel", channelKind: "EMAIL" })}
                  >
                    <Plus aria-hidden="true" />
                    Add email
                  </Button>
                  <Button
                    size="compact"
                    variant="secondary"
                    onClick={() => open({ kind: "channel", channelKind: "PHONE" })}
                  >
                    <Plus aria-hidden="true" />
                    Add phone
                  </Button>
                </>
              }
            >
              {emails.length + phones.length === 0 ? (
                <EmptyState icon="mail" message="No email or phone yet." />
              ) : (
                <ul className="m-0 flex list-none flex-col p-0">
                  {[...emails, ...phones].map((c) => (
                    <Row
                      key={c.channel_id}
                      icon={c.channel === "EMAIL" ? "mail" : "message"}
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
                                description: `${c.channel_value} is removed from this record.`,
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
              icon="home"
              title="Addresses"
              actions={
                <Button
                  size="compact"
                  variant="secondary"
                  onClick={() => open({ kind: "address" })}
                >
                  <Plus aria-hidden="true" />
                  Add address
                </Button>
              }
            >
              {groups.length === 0 ? (
                <EmptyState icon="home" message="No addresses yet." />
              ) : (
                groups.map((g) => (
                  <div key={g.kind} className="flex flex-col">
                    <SectionTitle as="h3" icon={ADDRESS_ICON[g.kind]}>
                      {g.label}
                    </SectionTitle>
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
                                    description: `${a.line1} is removed from this record.`,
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
                          {a.is_primary ? (
                            <span className="text-xs text-text-3">Primary</span>
                          ) : null}
                        </Row>
                      ))}
                    </ul>
                  </div>
                ))
              )}
            </Section>

            <Section
              id="party-tax"
              icon="tax"
              title="Tax numbers"
              actions={
                <Button size="compact" variant="secondary" onClick={() => open({ kind: "tax" })}>
                  <Plus aria-hidden="true" />
                  Add tax number
                </Button>
              }
            >
              {p.tax_identities.length === 0 ? (
                <EmptyState icon="tax" message="No tax numbers yet." />
              ) : (
                <ul className="m-0 flex list-none flex-col p-0">
                  {p.tax_identities.map((t) => (
                    <Row
                      key={t.tax_identity_id}
                      icon={t.checksum_valid === false ? "warning" : "document"}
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
                                description: `${t.identity_value} is removed from this record.`,
                                patch: {
                                  remove_tax_identities: [
                                    {
                                      jurisdiction: t.jurisdiction,
                                      identity_type: t.identity_type,
                                    },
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

            <PartyWithholding partyId={p.party_id} />

            {wantsBank ? (
              <Section
                id="party-bank"
                icon="bank"
                title="Bank details"
                actions={
                  <Button size="compact" variant="secondary" onClick={() => open({ kind: "bank" })}>
                    <Plus aria-hidden="true" />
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
                  <EmptyState icon="bank" message="No bank details yet." />
                ) : (
                  <ul className="m-0 flex list-none flex-col p-0">
                    {(banks.data ?? []).map((b) => (
                      <Row key={b.beneficiary_id} icon="bank">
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
          </TabsContent>
        </Tabs>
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
