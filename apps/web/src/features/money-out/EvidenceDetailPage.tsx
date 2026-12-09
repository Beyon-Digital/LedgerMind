import { useQuery, useQueryClient } from "@tanstack/react-query";

import { Badge, Button, EmptyState, ErrorState, PageHeader, RecordRow, Text } from "@finops/ui";
import { Skeleton } from "@finops/ui/primitives";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { SectionCard } from "../money-in/shared";
import { moneyOutReads, setEvidenceHold, submissionKey } from "./api";
import { documentTypeIcon } from "./rowIcons";

const RUN_STATUS_TONES: Record<string, "neutral" | "accent" | "success" | "warning" | "danger"> = {
  COMPLETED: "success",
  PARTIAL: "warning",
  FAILED: "danger",
};

/** screen.evidence — "Document" (workspace layout). The vault
 * object itself: versions, extraction runs, and the finance records it
 * supports. Verification and legal hold are explicit commands — the record
 * stays immutable. */
export function EvidenceDetailPage({ evidenceId }: { evidenceId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const object = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence", evidenceId],
    queryFn: () => moneyOutReads.getEvidenceObject(evidenceId),
    staleTime: stale.feed,
  });
  const versions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence-versions", evidenceId],
    queryFn: () => moneyOutReads.listEvidenceVersions(evidenceId),
    staleTime: stale.feed,
    enabled: !!object.data,
  });
  const runs = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence-runs", evidenceId],
    queryFn: () => moneyOutReads.listExtractionRuns(evidenceId),
    staleTime: stale.feed,
    enabled: !!object.data,
  });
  const refresh = async () => {
    await queryClient.invalidateQueries({
      queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence", evidenceId],
    });
    await object.refetch();
  };

  if (object.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Document" />
        <ErrorState
          title="Couldn't load the document"
          body={queryError(object.error)}
          onRetry={() => void object.refetch()}
        />
      </div>
    );
  }
  if (!object.data) {
    return (
      <div className="lm-page">
        <PageHeader title="Document" />
        {object.isLoading ? (
          <div role="status" aria-label="Loading the object" className="lm-grid-2">
            <div className="flex flex-col gap-4">
              <Skeleton className="h-48 w-full" />
            </div>
            <div className="flex flex-col gap-4">
              <Skeleton className="h-32 w-full" />
              <Skeleton className="h-32 w-full" />
            </div>
          </div>
        ) : null}
      </div>
    );
  }

  const doc = object.data;
  const runRows = runs.data?.runs ?? [];
  const versionRows = versions.data?.versions ?? [];

  return (
    <div className="lm-page">
      <PageHeader
        title="Document"
        actions={
          doc.legal_hold ? (
            <Badge tone="warning">Legal hold</Badge>
          ) : doc.redacted_at ? (
            <Badge tone="danger">Redacted</Badge>
          ) : (
            <Badge tone="neutral">Recorded</Badge>
          )
        }
      />
      <div className="lm-grid-2">
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <SectionCard
            icon={documentTypeIcon(doc.document_type)}
            title="The object"
            subtitle={doc.document_type.replace(/_/g, " ")}
          >
            <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
              {[
                ["Origin", doc.origin_channel],
                ["Received", doc.received_at ? shortDate(doc.received_at) : "—"],
                ["Retention", doc.retention_class],
                ["Encryption", doc.encryption_status],
                ["Checksum", `${doc.checksum_sha256.slice(0, 12)}…`],
                ["Book", doc.book_id ? `${doc.book_id.slice(0, 8)}…` : "Entity-wide"],
              ].map(([label, value]) => (
                <div
                  key={label}
                  style={{ display: "flex", justifyContent: "space-between", gap: 12 }}
                >
                  <Text variant="small" color="tertiary">
                    {label}
                  </Text>
                  <Text variant="smallMedium" color="primary">
                    {value}
                  </Text>
                </div>
              ))}
            </div>
            <Text variant="caption" color="tertiary">
              Object {doc.evidence_id.slice(0, 8)}… · scan {doc.scan_status}
            </Text>
          </SectionCard>
          <SectionCard icon="file" title="Versions">
            {versionRows.length === 0 ? (
              <EmptyState icon="file" title="No versions" />
            ) : (
              versionRows.map((version) => (
                <RecordRow
                  key={version.version_id}
                  icon="file"
                  title={`Version ${version.version_no}`}
                  subtitle={`${version.size_bytes != null ? `${version.size_bytes} bytes` : "size unknown"} · ${shortDate(version.created_at ?? undefined)}`}
                  status={{ label: `v${version.version_no}`, tone: "neutral" }}
                />
              ))
            )}
          </SectionCard>
          <SectionCard icon="sparkles" title="Extraction runs">
            {runRows.length === 0 ? (
              <EmptyState icon="sparkles" title="No extractions yet" />
            ) : (
              runRows.map((run) => (
                <RecordRow
                  key={run.run_id}
                  icon={
                    run.review_decision === "REJECTED" || run.status === "FAILED"
                      ? "error"
                      : run.review_decision
                        ? "check"
                        : run.status === "COMPLETED"
                          ? "sparkles"
                          : run.status === "PARTIAL"
                            ? "warning"
                            : "clock"
                  }
                  title={`${run.parser_name} ${run.parser_version}`}
                  subtitle={`${run.model_name ?? "no model"} · ${shortDate(run.created_at ?? undefined)}`}
                  status={{
                    label: run.review_decision
                      ? `Reviewed ${run.review_decision.toLowerCase()}`
                      : (run.status ?? "PENDING"),
                    tone:
                      run.review_decision === "REJECTED"
                        ? "danger"
                        : (RUN_STATUS_TONES[run.status] ?? "neutral"),
                  }}
                />
              ))
            )}
          </SectionCard>
        </div>
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          {/* Contract gap: no REST read exposes evidence_links —
              `evidence/list_for_object` returns extraction runs, and the
              `links::for_evidence` query has no route. Link traversal and
              the verify action land when the read ships. */}
          <SectionCard icon="shield" title="Custody">
            <div className="lm-form">
              <Button
                variant="secondary"
                onClick={async () => {
                  await setEvidenceHold(
                    doc.evidence_id,
                    !doc.legal_hold,
                    doc.row_version,
                    submissionKey("evidence.set_hold", {
                      evidenceId: doc.evidence_id,
                      hold: !doc.legal_hold,
                    }),
                  );
                  await refresh();
                }}
              >
                {doc.legal_hold ? "Release the hold" : "Place a legal hold"}
              </Button>
              {doc.redacted_at ? (
                <Text variant="caption" color="tertiary">
                  Redacted {shortDate(doc.redacted_at ?? undefined)}
                  {doc.redaction_reason ? ` — ${doc.redaction_reason}` : ""}
                </Text>
              ) : null}
            </div>
          </SectionCard>
        </div>
      </div>
    </div>
  );
}
