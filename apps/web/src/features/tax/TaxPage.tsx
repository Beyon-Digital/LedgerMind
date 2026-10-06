//! `screen.tax` (expert-workbench) — "Tax readiness": extension packs are
//! the v2 tax surface (no `tax.*` namespace — the packs' `config_rows`
//! carry `tax_rate` / `return_form` / `numbering` / `payment_file` /
//! `reporting_map` rows with jurisdiction + effective windows). The page
//! lists packs, drills into one pack's config rows grouped by row_kind,
//! and surfaces the pack's activation events.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Badge, CardShell, Select, Text } from "@finops/ui";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  FactGrid,
  TableCard,
  Workbench,
  fmtDate,
  fmtDateTime,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../workbench/Workbench";
import {
  getExtensionPack,
  listExtensionPacks,
  type ExtensionActivationRow,
  type ExtensionConfigRow,
  type ExtensionPackRow,
} from "../../lib/workbench";

const TAX_ROW_KINDS = ["tax_rate", "return_form", "numbering", "payment_file", "reporting_map"];

export function TaxPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [packKey, setPackKey] = useState<{ pack_id: string; pack_version: string } | null>(null);
  const [kindFilter, setKindFilter] = useState("");

  const packs = useQuery({
    queryKey: workspaceKeys.tax(tenant),
    staleTime: stale.taxPacks,
    queryFn: ({ signal }) => listExtensionPacks({ signal }),
  });
  const pack = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "pack", packKey?.pack_id, packKey?.pack_version],
    staleTime: stale.taxPacks,
    enabled: packKey != null,
    queryFn: ({ signal }) => getExtensionPack(packKey!.pack_id, packKey!.pack_version, { signal }),
  });

  const packList = packs.data?.items ?? [];
  const detail = pack.data;
  const configRows = (detail?.config_rows ?? []).filter(
    (r) => !kindFilter || r.row_kind === kindFilter,
  );
  const activations = detail?.activations ?? [];
  const taxKindCount = (k: string) =>
    (detail?.config_rows ?? []).filter((r) => r.row_kind === k).length;

  return (
    <Workbench
      title="Tax readiness"
      subtitle="Jurisdiction packs, rates and return forms — extension packs carry the tax surface."
      actions={packKey ? <Badge tone="neutral">pack {shortId(packKey.pack_id)}</Badge> : undefined}
    >
      <TableCard<ExtensionPackRow>
        title="Packs"
        subtitle="Installed jurisdiction packs — pick one to inspect its config rows."
        columns={[
          { label: "Pack", width: "2fr", render: (p) => p.display_name },
          { label: "Version", width: "90px", render: (p) => p.pack_version },
          { label: "Kind", width: "90px", render: (p) => titleCase(p.kind) },
          { label: "Jurisdiction", width: "110px", render: (p) => pick(p.jurisdiction) },
          {
            label: "State",
            width: "100px",
            render: (p) => <Badge tone={statusTone(p.state)}>{titleCase(p.state)}</Badge>,
          },
          { label: "Scope", width: "110px", render: (p) => pick(p.activated_scope) },
          { label: "Installed", width: "140px", render: (p) => fmtDate(p.created_at) },
        ]}
        rows={packList}
        getKey={(p) => `${p.pack_id}-${p.pack_version}`}
        onRowClick={(p) => setPackKey({ pack_id: p.pack_id, pack_version: p.pack_version })}
        loading={packs.isLoading}
        error={packs.error ? queryError(packs.error) : null}
        onRetry={() => void packs.refetch()}
        emptyTitle="No packs installed"
        emptyBody="Tax packs are installed per entity — none are registered here yet."
      />
      {packKey ? (
        <>
          {detail ? (
            <CardShell
              title={`${detail.display_name} ${detail.pack_version}`}
              subtitle={`${pick(detail.jurisdiction)} · compat ${detail.compat_min}–${detail.compat_max}`}
            >
              <FactGrid
                facts={[
                  { label: "Pack", value: detail.pack_id },
                  { label: "Manifest", value: shortId(detail.manifest_hash) },
                  {
                    label: "State",
                    value: <Badge tone={statusTone(detail.state)}>{titleCase(detail.state)}</Badge>,
                  },
                  { label: "Reviewed", value: fmtDateTime(detail.reviewed_at) },
                  { label: "Tax rates", value: String(taxKindCount("tax_rate")) },
                  { label: "Return forms", value: String(taxKindCount("return_form")) },
                ]}
              />
            </CardShell>
          ) : null}
          <TableCard<ExtensionConfigRow>
            title="Config rows"
            subtitle="Pack config — rates, forms, numbering, payment files, reporting maps."
            columns={[
              { label: "Key", width: "1.6fr", render: (r) => r.row_key },
              { label: "Kind", width: "110px", render: (r) => titleCase(r.row_kind) },
              { label: "Jurisdiction", width: "110px", render: (r) => pick(r.jurisdiction) },
              { label: "From", width: "110px", render: (r) => fmtDate(r.effective_from) },
              { label: "To", width: "110px", render: (r) => fmtDate(r.effective_to) },
              {
                label: "Payload",
                width: "2fr",
                render: (r) => (r.payload != null ? JSON.stringify(r.payload).slice(0, 120) : "—"),
              },
            ]}
            rows={configRows}
            getKey={(r, i) => `${r.row_key}-${i}`}
            filter={{
              extra: (
                <Select
                  size="md"
                  value={kindFilter}
                  onChange={(e) => setKindFilter(e.currentTarget.value)}
                  aria-label="Row kind"
                >
                  <option value="">All kinds</option>
                  {TAX_ROW_KINDS.map((k) => (
                    <option key={k} value={k}>
                      {titleCase(k)}
                    </option>
                  ))}
                </Select>
              ),
            }}
            loading={pack.isLoading}
            error={pack.error ? queryError(pack.error) : null}
            onRetry={() => void pack.refetch()}
            emptyTitle="No config rows"
            emptyBody="This pack has no config rows of this kind."
          />
          <TableCard<ExtensionActivationRow>
            title="Activation events"
            columns={[
              { label: "Event", width: "130px", render: (a) => titleCase(a.event) },
              { label: "Scope", width: "110px", render: (a) => pick(a.scope) },
              { label: "As of", width: "110px", render: (a) => fmtDate(a.as_of) },
              { label: "Reviewed", width: "140px", render: (a) => fmtDateTime(a.reviewed_at) },
              { label: "Created", width: "140px", render: (a) => fmtDateTime(a.created_at) },
              { label: "Command", width: "90px", render: (a) => shortId(a.command_id) },
            ]}
            rows={activations}
            getKey={(a) => a.activation_id}
            loading={pack.isLoading}
            error={pack.error ? queryError(pack.error) : null}
            onRetry={() => void pack.refetch()}
            emptyTitle="No activations"
            emptyBody="This pack has no activation events."
          />
          <Text variant="small" color="tertiary">
            There is no dedicated tax namespace in the v2 API — rates and forms live in pack config
            rows; filings remain an honest gap for this surface.
          </Text>
        </>
      ) : null}
    </Workbench>
  );
}
