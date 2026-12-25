//! The Requests tab of Purchases — "Request a purchase": the small-business
//! front onto `procurement.requisition.create` plus a requisition list
//! (`procurement/list_requisitions`) whose rows open the inspector
//! (`procurement/get_requisition`) with its lines and events. It was the whole
//! Procurement page before purchase orders arrived.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, formatAmount } from "@finops/api-client";

import type { IconName } from "@finops/icons";
import { Badge, Button, CardShell, FormField, Select, TextField } from "@finops/ui";
import { IconChip } from "@finops/ui/primitives";
import { routeCommandError } from "../common/RecoveryPages";
import { useAttempt } from "../../lib/attempt";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  BookScopeSelect,
  FactGrid,
  TableCard,
  fmtDate,
  fmtDateTime,
  pick,
  shortId,
  statusTone,
  titleCase,
  useBookScope,
} from "../workbench/Workbench";
import {
  createRequisition,
  getRequisition,
  listRequisitions,
  type ProcurementRequisitionDetail,
  type ProcurementRequisitionEventRow,
  type ProcurementRequisitionLineRow,
  type ProcurementRequisitionRow,
} from "../../lib/workbench";

/** Where a request stands, as a picture; the State column says it in words. */
function stateIcon(lifecycle: string): IconName {
  const tone = statusTone(lifecycle);
  if (tone === "success") return "success";
  if (tone === "danger") return "error";
  return tone === "warning" ? "clock" : "document";
}

const isUuid = (v: string) => /^[\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12}$/i.test(v.trim());

function RequisitionDetail({
  requisitionId,
  onClose,
}: {
  requisitionId: string;
  onClose: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const detail = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "requisition", requisitionId],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getRequisition(requisitionId, { signal }),
  });
  const d: ProcurementRequisitionDetail | undefined = detail.data;
  const r = d?.requisition;
  const lines: ProcurementRequisitionLineRow[] = d?.lines ?? [];
  const events: ProcurementRequisitionEventRow[] = d?.events ?? [];
  return (
    <>
      {detail.isLoading ? (
        <TableCard
          icon="procurement"
          title={`Requisition ${shortId(requisitionId)}`}
          columns={[{ label: "", render: () => "" }]}
          rows={[]}
          getKey={(_, i) => i}
          loading
          emptyTitle="Loading"
        />
      ) : detail.error ? (
        <TableCard
          icon="procurement"
          title={`Requisition ${shortId(requisitionId)}`}
          columns={[{ label: "", render: () => "" }]}
          rows={[]}
          getKey={(_, i) => i}
          error={queryError(detail.error)}
          onRetry={() => void detail.refetch()}
          emptyTitle="Couldn't load"
        />
      ) : null}
      {r ? (
        <>
          <CardShell icon="procurement" title={`Requisition ${shortId(requisitionId)}`}>
            <FactGrid
              facts={[
                { label: "Requisition", value: r.requisition_id },
                { label: "Book", value: shortId(r.book_id) },
                { label: "Currency", value: r.currency },
                {
                  label: "State",
                  value: <Badge tone={statusTone(r.lifecycle)}>{titleCase(r.lifecycle)}</Badge>,
                },
                { label: "Estimated total", value: formatAmount(r.estimated_total, r.currency) },
                { label: "Reserved", value: formatAmount(r.reserved_amount, r.currency) },
                { label: "Needed by", value: fmtDate(r.needed_by) },
                { label: "Justification", value: pick(r.justification) },
                {
                  label: "Requester",
                  value: `${titleCase(r.requester_kind)} · ${shortId(r.requester_id)}`,
                },
                { label: "Approval", value: shortId(r.approval_id) },
                { label: "Converted PO", value: shortId(r.converted_po_id) },
                { label: "Created", value: fmtDateTime(r.created_at) },
              ]}
            />
          </CardShell>
          <TableCard<ProcurementRequisitionLineRow>
            icon="tasks"
            title="Lines"
            columns={[
              { label: "Description", width: "2fr", render: (l) => l.description },
              { label: "Kind", width: "110px", render: (l) => titleCase(l.line_kind) },
              { label: "Qty", width: "80px", align: "right", render: (l) => l.quantity },
              {
                label: "Est. unit price",
                width: "130px",
                align: "right",
                render: (l) => formatAmount(l.estimated_unit_price, r.currency),
              },
              { label: "UoM", width: "70px", render: (l) => pick(l.uom_code) },
            ]}
            rows={lines}
            getKey={(l, i) => l.requisition_line_id ?? i}
            emptyTitle="No lines"
          />
          <TableCard<ProcurementRequisitionEventRow>
            icon="clock"
            title="Events"
            columns={[
              { label: "Seq", width: "50px", align: "right", render: (e) => String(e.seq) },
              { label: "Event", width: "1.4fr", render: (e) => titleCase(e.kind) },
              { label: "Recorded", width: "160px", render: (e) => fmtDateTime(e.created_at) },
              { label: "Command", width: "1fr", render: (e) => shortId(e.command_id) },
            ]}
            rows={events}
            getKey={(e, i) => e.event_id ?? i}
            emptyTitle="No events"
          />
          <Button variant="ghost" onClick={onClose}>
            Close requisition
          </Button>
        </>
      ) : null}
    </>
  );
}

export function RequisitionsPanel(): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const scope = useBookScope();
  const [showForm, setShowForm] = useState(false);
  const [lookupId, setLookupId] = useState("");
  const [inspecting, setInspecting] = useState<string | null>(null);

  const requisitions = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "requisitions"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listRequisitions({ signal }),
  });
  // Form state — one line is the common small-business case; the spec
  // supports more but the workbench keeps the form minimal.
  const [currency, setCurrency] = useState("INR");
  const [neededBy, setNeededBy] = useState("");
  const [justification, setJustification] = useState("");
  const [description, setDescription] = useState("");
  const [quantity, setQuantity] = useState("1");
  const [unitPrice, setUnitPrice] = useState("");
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [receiptInfo, setReceiptInfo] = useState<string | null>(null);
  const needle = lookupId.trim().toLowerCase();
  const requisitionRows = (requisitions.data?.items ?? []).filter(
    (r) =>
      needle === "" ||
      r.requisition_id.toLowerCase().includes(needle) ||
      r.lifecycle.toLowerCase().includes(needle),
  );

  const attempt = useAttempt("procurement.requisition.create");
  const submit = useMutation({
    meta: { success: "Requisition submitted" },
    mutationFn: async () => {
      const spec = {
        book_id: scope.bookId,
        currency,
        needed_by: neededBy || null,
        justification: justification || null,
        lines: [
          {
            line_kind: "GOODS",
            description,
            quantity,
            estimated_unit_price: unitPrice || "0.0000",
          },
        ],
      };
      return attempt.hold(spec, async (idempotencyKey) => {
        try {
          return await createRequisition(spec, idempotencyKey);
        } catch (e) {
          routeCommandError(e, {
            operation: "procurement.requisition.create",
            idempotencyKey,
          });
          throw e;
        }
      });
    },
    onSuccess: (result) => {
      const receipt = result.receipt;
      const businessIds = (receipt?.business_ids ?? {}) as Record<string, unknown>;
      const resultObj = (receipt?.result ?? {}) as Record<string, unknown>;
      const requisitionId = [
        businessIds.requisition_id,
        resultObj.requisition_id,
        ...(result.effects ?? []).map((e) => {
          // `target` serializes as {id, kind} on the wire despite the
          // generated `string | null` type — unwrap either shape.
          const t = e.target as unknown;
          return typeof t === "string" ? t : ((t as { id?: string } | null)?.id ?? null);
        }),
      ].find((v): v is string => typeof v === "string" && isUuid(v));
      setReceiptInfo(
        requisitionId ? `Requisition ${shortId(requisitionId)} submitted.` : "Submitted.",
      );
      if (requisitionId && isUuid(requisitionId)) setInspecting(requisitionId);
      setShowForm(false);
      void invalidateLedgerWrites(queryClient, tenant);
      void requisitions.refetch();
    },
    onError: (e) => {
      setSubmitError(e instanceof ApiError ? `${e.code ?? "error"}: ${e.message}` : queryError(e));
    },
  });

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <BookScopeSelect scope={scope} />
        <div className="ml-auto">
          <Button icon="plus" onClick={() => setShowForm(true)}>
            New request
          </Button>
        </div>
      </div>
      <div className="lm-wb-body">
        {receiptInfo ? (
          <TableCard
            icon="inbox"
            title="Submitted"
            columns={[{ label: "", render: () => receiptInfo }]}
            rows={[1]}
            getKey={(_, i) => i}
            emptyTitle=""
          />
        ) : null}
        <TableCard<ProcurementRequisitionRow>
          title="Requisitions"
          columns={[
            {
              label: "Requisition",
              width: "160px",
              render: (r) => (
                <span className="flex items-center gap-2">
                  <IconChip icon={stateIcon(r.lifecycle)} size="sm" />
                  {shortId(r.requisition_id)}
                </span>
              ),
            },
            {
              label: "State",
              width: "110px",
              render: (r) => <Badge tone={statusTone(r.lifecycle)}>{titleCase(r.lifecycle)}</Badge>,
            },
            {
              label: "Est. total",
              width: "130px",
              align: "right",
              render: (r) => formatAmount(r.estimated_total, r.currency),
            },
            { label: "Currency", width: "90px", render: (r) => r.currency },
            { label: "Needed by", width: "120px", render: (r) => fmtDate(r.needed_by) },
            { label: "Created", width: "1fr", render: (r) => fmtDateTime(r.created_at) },
          ]}
          rows={requisitionRows}
          getKey={(r) => r.requisition_id}
          onRowClick={(r) => setInspecting(r.requisition_id)}
          loading={requisitions.isLoading}
          error={requisitions.error ? queryError(requisitions.error) : null}
          onRetry={() => void requisitions.refetch()}
          emptyTitle="No requisitions"
          filter={{
            search: lookupId,
            onSearchChange: setLookupId,
            searchPlaceholder: "Filter id or state…",
          }}
        />
        {inspecting ? (
          <RequisitionDetail requisitionId={inspecting} onClose={() => setInspecting(null)} />
        ) : null}
        {showForm ? (
          <FormCard
            currency={currency}
            setCurrency={setCurrency}
            neededBy={neededBy}
            setNeededBy={setNeededBy}
            justification={justification}
            setJustification={setJustification}
            description={description}
            setDescription={setDescription}
            quantity={quantity}
            setQuantity={setQuantity}
            unitPrice={unitPrice}
            setUnitPrice={setUnitPrice}
            error={submitError}
            pending={submit.isPending}
            onSubmit={() => submit.mutate()}
            onClose={() => {
              setShowForm(false);
              setSubmitError(null);
            }}
          />
        ) : null}
      </div>
    </div>
  );
}

/** The create-request card — kept inside the page so form state stays local. */
function FormCard({
  currency,
  setCurrency,
  neededBy,
  setNeededBy,
  justification,
  setJustification,
  description,
  setDescription,
  quantity,
  setQuantity,
  unitPrice,
  setUnitPrice,
  error,
  pending,
  onSubmit,
  onClose,
}: {
  currency: string;
  setCurrency: (v: string) => void;
  neededBy: string;
  setNeededBy: (v: string) => void;
  justification: string;
  setJustification: (v: string) => void;
  description: string;
  setDescription: (v: string) => void;
  quantity: string;
  setQuantity: (v: string) => void;
  unitPrice: string;
  setUnitPrice: (v: string) => void;
  error: string | null;
  pending: boolean;
  onSubmit: () => void;
  onClose: () => void;
}): React.JSX.Element {
  const valid =
    currency.trim().length === 3 && description.trim().length > 0 && quantity.trim().length > 0;
  return (
    <div className="lm-grid-2" style={{ gridColumn: "1 / -1" }}>
      <FormField label="What do you need?">
        <TextField value={description} onChange={(e) => setDescription(e.currentTarget.value)} />
      </FormField>
      <FormField label="Currency">
        <Select
          size="md"
          value={currency}
          onChange={(e) => setCurrency(e.currentTarget.value)}
          aria-label="Currency"
        >
          <option value="INR">INR</option>
          <option value="USD">USD</option>
          <option value="EUR">EUR</option>
        </Select>
      </FormField>
      <FormField label="Quantity">
        <TextField
          value={quantity}
          onChange={(e) => setQuantity(e.currentTarget.value)}
          placeholder="1"
          inputMode="decimal"
        />
      </FormField>
      <FormField label="Estimated unit price">
        <TextField
          value={unitPrice}
          onChange={(e) => setUnitPrice(e.currentTarget.value)}
          placeholder="0.0000"
          inputMode="decimal"
        />
      </FormField>
      <FormField label="Needed by">
        <TextField
          type="date"
          value={neededBy}
          onChange={(e) => setNeededBy(e.currentTarget.value)}
        />
      </FormField>
      <FormField label="Justification">
        <TextField
          value={justification}
          onChange={(e) => setJustification(e.currentTarget.value)}
        />
      </FormField>
      {error ? <Badge tone="danger">{error}</Badge> : null}
      <div style={{ display: "flex", gap: 8 }}>
        <Button variant="primary" onClick={onSubmit} loading={pending} disabled={!valid}>
          Submit request
        </Button>
        <Button variant="ghost" onClick={onClose}>
          Cancel
        </Button>
      </div>
    </div>
  );
}
