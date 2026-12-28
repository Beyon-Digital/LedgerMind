//! One contact in full: Summary, Transactions and Details, as the server stores
//! them (`commercial/get_party` and `list_headers?party_id=`).

import React, { useState } from "react";
import { View } from "react-native";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import { formatAmount, formatMoney } from "@finops/api-client";
import {
  ErrorState,
  NativeButton,
  NativeForm,
  NativeHost,
  NativeRow,
  NativeSection,
  StatusTabs,
} from "@finops/ui-native";

import { AskCopilotButton } from "../../components/ask-copilot-button";
import { ScreenShell } from "../../components/shell";
import {
  ADDRESS_KINDS,
  addressLines,
  countryLabel,
  duplicateReasons,
  getParty,
  listBeneficiaries,
  listPartyDocuments,
  listPaymentTerms,
  partyRefusal,
  ROLE_LABEL,
  sortAddresses,
  taxTreatmentLabel,
  termsLabel,
  type HeaderRow,
  type PartyAddress,
  type PartyChannel,
  type PartyDuplicate,
  type PartyRecord,
  type PartyTaxIdentity,
} from "../../lib/contacts";
import { suiteKeys, useCan } from "../../lib/items";
import { getPreferences } from "../../lib/preferences";
import { stale } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { fmtDate, titleCase } from "../../lib/workbench";
import { InlineError, ListBody, Loading, styles } from "../items/parts";
import {
  AddressSheet,
  BankSheet,
  ChannelSheet,
  DetailsSheet,
  MergeSheet,
  TaxNumberSheet,
  usePartyWrite,
} from "./PartySheets";

type Tab = "summary" | "transactions" | "details";

const TABS: Array<{ value: Tab; label: string }> = [
  { value: "summary", label: "Summary" },
  { value: "transactions", label: "Transactions" },
  { value: "details", label: "Details" },
];

type Editor =
  | { kind: "details" }
  | { kind: "channel"; channelKind: "EMAIL" | "PHONE"; channel?: PartyChannel }
  | { kind: "address"; address?: PartyAddress }
  | { kind: "tax"; identity?: PartyTaxIdentity }
  | { kind: "bank" }
  | { kind: "merge"; other: PartyDuplicate };

function Transactions({ partyId }: { partyId: string }): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const list = useInfiniteQuery({
    queryKey: suiteKeys(tenant).headers(partyId),
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      listPartyDocuments(partyId, pageParam, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  // Only invoices have a screen reached by their header, as on the web.
  const open = (row: HeaderRow) =>
    row.document_kind === "INVOICE"
      ? () =>
          router.push(
            `/money/invoices/${row.header_id}${row.status === "DRAFT" ? "/edit" : ""}` as never,
          )
      : undefined;

  return (
    <ListBody
      loading={list.isPending}
      error={rows.length ? null : list.error}
      errorTitle="Transactions could not be loaded"
      onRefresh={() => list.refetch()}
      empty={
        rows.length ? null : { icon: "document", title: "No transactions yet." }
      }
    >
      {rows.map((row) => (
        <NativeRow
          key={row.header_id}
          title={`${titleCase(row.document_kind)} ${row.document_number ?? row.temporary_ref}`}
          subtitle={`${fmtDate(row.issue_date ?? row.created_at)}${
            row.due_date ? ` · Due ${fmtDate(row.due_date)}` : ""
          }`}
          // A draft has no header total until it is issued.
          amount={formatAmount(
            row.status === "DRAFT" ? row.lines_gross_total : row.gross_total,
            row.currency,
          )}
          value={titleCase(row.status)}
          onPress={open(row)}
        />
      ))}
      {list.hasNextPage ? (
        <NativeButton
          variant="plain"
          label={list.isFetchNextPageError ? "Try again" : "Show more"}
          disabled={list.isFetchingNextPage}
          onPress={() => void list.fetchNextPage()}
        />
      ) : null}
    </ListBody>
  );
}

function Summary({
  party,
  editable,
  edit,
}: {
  party: PartyRecord;
  editable: boolean;
  edit: (editor: Editor) => void;
}): React.JSX.Element {
  const router = useRouter();
  const reactivate = usePartyWrite(party);
  const open = (id: string) => router.push(`/contacts/${id}` as never);
  return (
    <>
      {reactivate.error ? (
        <View style={styles.padded}>
          <InlineError message={partyRefusal(reactivate.error)} />
        </View>
      ) : null}
      <NativeHost>
        <NativeForm>
          {party.merged_into ? (
            <NativeSection>
              <NativeRow
                title={`Merged into ${party.merged_into.display_name}`}
                onPress={() => open(party.merged_into!.party_id)}
              />
            </NativeSection>
          ) : null}
          {party.warnings.length ? (
            <NativeSection title="Things to check">
              {party.warnings.map((w) => (
                <NativeRow
                  key={`${w.code}-${w.address_id ?? ""}`}
                  title={`Check: ${w.message}`}
                />
              ))}
            </NativeSection>
          ) : null}
          {party.duplicates.length && !party.merged_into ? (
            <NativeSection title="Possible duplicates">
              {party.duplicates.flatMap((d) => [
                <NativeRow
                  key={d.party_id}
                  title={d.display_name}
                  subtitle={duplicateReasons(d.reasons)}
                  value={d.status === "INACTIVE" ? "Inactive" : undefined}
                  onPress={() => open(d.party_id)}
                />,
                editable ? (
                  <NativeButton
                    key={`merge-${d.party_id}`}
                    variant="plain"
                    label={`Merge ${d.display_name}`}
                    onPress={() => edit({ kind: "merge", other: d })}
                  />
                ) : null,
              ])}
            </NativeSection>
          ) : null}
          <NativeSection title="Summary">
            <NativeRow
              title="Status"
              value={party.status === "ACTIVE" ? "Active" : "Inactive"}
              tone={party.status === "ACTIVE" ? "success" : "neutral"}
            />
            <NativeRow
              title="Roles"
              value={party.roles.map((r) => ROLE_LABEL[r]).join(", ")}
            />
            <NativeRow
              title="Payment terms"
              value={
                party.default_payment_terms
                  ? termsLabel(party.default_payment_terms)
                  : "No default"
              }
            />
            <NativeRow
              title="Tax treatment"
              value={taxTreatmentLabel(party.tax_treatment)}
            />
            <NativeRow
              title="Credit limit"
              amount={
                party.credit_limit
                  ? formatMoney(party.credit_limit, party.default_currency)
                  : undefined
              }
              value={party.credit_limit ? undefined : "No limit"}
            />
            <NativeRow
              title="Default currency"
              value={party.default_currency ?? "Workspace currency"}
            />
            <NativeRow title="Notes" subtitle={party.notes || "None"} />
          </NativeSection>
          {party.merged_from.length ? (
            <NativeSection title="Merged into this record">
              {party.merged_from.map((m) => (
                <NativeRow key={m.party_id} title={m.display_name} />
              ))}
            </NativeSection>
          ) : null}
          {editable ? (
            <NativeSection>
              <NativeButton
                variant="plain"
                label="Edit details"
                onPress={() => edit({ kind: "details" })}
              />
              {party.status === "INACTIVE" ? (
                <NativeButton
                  variant="plain"
                  label="Reactivate"
                  disabled={reactivate.isPending}
                  onPress={() => reactivate.mutate({ status: "ACTIVE" })}
                />
              ) : null}
            </NativeSection>
          ) : null}
        </NativeForm>
      </NativeHost>
    </>
  );
}

function Details({
  party,
  editable,
  edit,
}: {
  party: PartyRecord;
  editable: boolean;
  edit: (editor: Editor) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const wantsBank =
    party.roles.includes("VENDOR") || party.roles.includes("PAYEE");
  const banks = useQuery({
    queryKey: suiteKeys(tenant).beneficiaries(party.party_id),
    staleTime: stale.accounts,
    enabled: wantsBank,
    queryFn: ({ signal }) => listBeneficiaries(party.party_id, { signal }),
  });
  const channels = [
    ...party.channels.filter((c) => c.channel === "EMAIL"),
    ...party.channels.filter((c) => c.channel === "PHONE"),
  ];
  const add = (label: string, editor: Editor) =>
    editable ? (
      <NativeButton
        variant="plain"
        label={label}
        onPress={() => edit(editor)}
      />
    ) : null;
  const change = (editor: Editor) =>
    editable ? () => edit(editor) : undefined;

  // The sections are native rows, which cannot draw a skeleton: the bank
  // details arrive with the page.
  if (wantsBank && banks.isPending) return <Loading />;
  return (
    <>
      {banks.error ? (
        <ErrorState
          title="Bank details could not be loaded"
          body={queryError(banks.error)}
          onRetry={() => void banks.refetch()}
        />
      ) : null}
      <NativeHost>
        <NativeForm>
          <NativeSection title="Contact">
            {channels.length ? null : (
              <NativeRow title="No email or phone yet." />
            )}
            {channels.map((c) => (
              <NativeRow
                key={c.channel_id}
                title={c.channel_value}
                subtitle={`${c.channel === "EMAIL" ? "Email" : "Phone"}${c.is_primary ? " · Main" : ""}`}
                onPress={change({
                  kind: "channel",
                  channelKind: c.channel === "PHONE" ? "PHONE" : "EMAIL",
                  channel: c,
                })}
              />
            ))}
            {add("Add email", { kind: "channel", channelKind: "EMAIL" })}
            {add("Add phone", { kind: "channel", channelKind: "PHONE" })}
          </NativeSection>
          <NativeSection title="Addresses">
            {party.addresses.length ? null : (
              <NativeRow title="No addresses yet." />
            )}
            {sortAddresses(party.addresses).map((a) => (
              <NativeRow
                key={a.address_id}
                title={a.line1}
                subtitle={[
                  ADDRESS_KINDS.find((k) => k.value === a.address_kind)?.label,
                  a.is_primary ? "Primary" : null,
                  ...addressLines(a).slice(1),
                ]
                  .filter(Boolean)
                  .join(" · ")}
                onPress={change({ kind: "address", address: a })}
              />
            ))}
            {add("Add address", { kind: "address" })}
          </NativeSection>
          <NativeSection title="Tax numbers">
            {party.tax_identities.length ? null : (
              <NativeRow title="No tax numbers yet." />
            )}
            {party.tax_identities.map((t) => (
              <NativeRow
                key={t.tax_identity_id}
                title={t.identity_value}
                subtitle={[
                  t.identity_type,
                  countryLabel(t.jurisdiction),
                  t.state_name ? `Registered in ${t.state_name}` : null,
                ]
                  .filter(Boolean)
                  .join(" · ")}
                value={
                  t.checksum_valid === false ? "Check this number" : undefined
                }
                tone="danger"
                onPress={change({ kind: "tax", identity: t })}
              />
            ))}
            {add("Add tax number", { kind: "tax" })}
          </NativeSection>
          {wantsBank ? (
            <NativeSection title="Bank details">
              {banks.data?.length === 0 ? (
                <NativeRow title="No bank details yet." />
              ) : null}
              {banks.data?.map((b) => (
                <NativeRow
                  key={b.beneficiary_id}
                  title={b.label}
                  subtitle={`${b.account_display} · ${b.currency}`}
                  value={
                    b.details_stored === false
                      ? "Account number not stored"
                      : undefined
                  }
                  tone="danger"
                />
              ))}
              {add("Add bank details", { kind: "bank" })}
            </NativeSection>
          ) : null}
        </NativeForm>
      </NativeHost>
    </>
  );
}

export function ContactRecordScreen(): React.JSX.Element {
  const router = useRouter();
  const { id } = useLocalSearchParams<{ id: string }>();
  const partyId = typeof id === "string" ? id : "";
  const tenant = useActiveTenant();
  const can = useCan();
  const keys = suiteKeys(tenant);
  const [tab, setTab] = useState<Tab>("summary");
  const [editor, setEditor] = useState<Editor | null>(null);
  const party = useQuery({
    queryKey: keys.party(partyId),
    staleTime: stale.accounts,
    enabled: partyId.length > 0,
    queryFn: ({ signal }) => getParty(partyId, { signal }),
  });
  const terms = useQuery({
    queryKey: keys.paymentTerms(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listPaymentTerms({ signal }),
  });
  const preferences = useQuery({
    queryKey: keys.preferences(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const p = party.data;
  const country = /^[A-Z]{2}$/.test(preferences.data?.country ?? "")
    ? preferences.data!.country
    : "IN";
  const editable = !!p && !p.merged_into && can("commercial.party.update");
  const close = () => setEditor(null);

  return (
    <ScreenShell
      route="/contacts"
      title={p?.display_name ?? "Contact"}
      scroll={false}
      bleed
      headerActions={[
        // A grouped form has no pull to refresh.
        {
          icon: "refresh",
          label: "Refresh",
          onPress: () => void party.refetch(),
        },
      ]}
    >
      {party.isPending ? (
        <Loading />
      ) : !p ? (
        <ErrorState
          title="The contact could not be loaded"
          body={queryError(party.error)}
          onRetry={() => void party.refetch()}
        />
      ) : (
        <>
          <View style={styles.padded}>
            <AskCopilotButton
              record={{ kind: "party", id: partyId, label: p.display_name }}
            />
            <StatusTabs options={TABS} value={tab} onChange={setTab} />
          </View>
          {tab === "summary" ? (
            <Summary party={p} editable={editable} edit={setEditor} />
          ) : null}
          {tab === "transactions" ? (
            <Transactions partyId={p.party_id} />
          ) : null}
          {tab === "details" ? (
            <Details party={p} editable={editable} edit={setEditor} />
          ) : null}
          {editor?.kind === "details" ? (
            <DetailsSheet party={p} terms={terms.data ?? []} onClose={close} />
          ) : null}
          {editor?.kind === "channel" ? (
            <ChannelSheet
              party={p}
              kind={editor.channelKind}
              channel={editor.channel}
              onClose={close}
            />
          ) : null}
          {editor?.kind === "address" ? (
            <AddressSheet
              party={p}
              address={editor.address}
              country={country}
              onClose={close}
            />
          ) : null}
          {editor?.kind === "tax" ? (
            <TaxNumberSheet
              party={p}
              identity={editor.identity}
              country={country}
              onClose={close}
            />
          ) : null}
          {editor?.kind === "bank" ? (
            <BankSheet partyId={p.party_id} onClose={close} />
          ) : null}
          {editor?.kind === "merge" ? (
            <MergeSheet
              party={p}
              other={editor.other}
              onClose={close}
              onMerged={(kept) => {
                if (kept !== p.party_id)
                  router.replace(`/contacts/${kept}` as never);
              }}
            />
          ) : null}
        </>
      )}
    </ScreenShell>
  );
}
