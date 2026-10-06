import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  ErrorState,
  PageHeader,
  RecordRow,
  Text,
} from "@finops/ui";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { moneyOutReads, setEvidenceHold, submissionKey, verifyEvidenceLink } from "./api";

const RUN_STATUS_TONES: Record<string, "neutral" | "accent" | "success" | "warning" | "danger"> = {
  COMPLETED: "success",
  PARTIAL: "warning",
  FAILED: "danger",
};

const LINK_STATUS_TONES: Record<string, "neutral" | "accent" | "success" | "warning" | "danger"> = {
  ASSERTED: "accent",
  VERIFIED: "success",
  SUPERSEDED: "neutral",
};

/** screen.evidence — "Follow the evidence" (workspace layout). The vault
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
  const links = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence-links", evidenceId],
    queryFn: () => moneyOutReads.listEvidenceLinks(evidenceId),
    staleTime: stale.feed,
    enabled: !!object.data,
  });

  const refresh = async () => {
    await queryClient.invalidateQueries({
      queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence", evidenceId],
    });
    await queryClient.invalidateQueries({
      queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence-links", evidenceId],
    });
    await object.refetch();
    await links.refetch();
  };

  if (object.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Follow the evidence" />
        <ErrorState
          title="Couldn't load the object"
          body={queryError(object.error)}
          onRetry={() => void object.refetch()}
        />
      </div>
    );
  }
  if (!object.data) {
    return (
      <div className="lm-page">
        <PageHeader
          title="Follow the evidence"
          subtitle={object.isLoading ? "Loading…" : undefined}
        />
      </div>
    );
  }

  const doc = object.data;
  const linkRows = links.data?.links ?? [];
  const runRows = runs.data?.runs ?? [];
  const versionRows = versions.data?.versions ?? [];

  return (
    <div className="lm-page">
      <PageHeader
        title="Follow the evidence"
        subtitle="Everything this document supports — the chain stays immutable."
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
          <CardShell title="The object" subtitle={doc.document_type.replace(/_/g, " ")}>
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
          </CardShell>
          <CardShell title="Versions" subtitle="Every byte revision is kept">
            {versionRows.length === 0 ? (
              <EmptyState
                icon="file"
                title="No versions"
                body="The vault holds no revisions yet."
              />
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
          </CardShell>
          <CardShell title="Extraction runs" subtitle="What each parser read — reviewed or pending">
            {runRows.length === 0 ? (
              <EmptyState
                icon="sparkles"
                title="No extractions yet"
                body="Extraction runs land here once the document is parsed."
              />
            ) : (
              runRows.map((run) => (
                <RecordRow
                  key={run.run_id}
                  icon="sparkles"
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
          </CardShell>
        </div>
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <CardShell title="Linked records" subtitle="The finance objects this evidence supports">
            {linkRows.length === 0 ? (
              <EmptyState
                icon="file"
                title="Nothing linked yet"
                body="Links appear here as bills, claims, and invoices consume the document."
              />
            ) : (
              linkRows.map((link) => (
                <RecordRow
                  key={link.link_id}
                  icon="receipt"
                  title={`${link.target_kind} ${link.target_id.slice(0, 8)}…`}
                  subtitle={`${link.link_kind} · ${shortDate(link.created_at ?? undefined)}`}
                  status={{
                    label: link.status,
                    tone: LINK_STATUS_TONES[link.status] ?? "neutral",
                  }}
                  trailingTop={
                    link.status === "ASSERTED" ? (
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={async () => {
                          await verifyEvidenceLink(
                            link.link_id,
                            submissionKey("evidence.verify_link", { linkId: link.link_id }),
                          );
                          await refresh();
                        }}
                      >
                        Verify
                      </Button>
                    ) : undefined
                  }
                />
              ))
            )}
          </CardShell>
          <CardShell title="Custody" subtitle="Holds and redaction stay explicit">
            <div className="lm-form">
              <Text variant="small" color="secondary">
                A legal hold freezes this object for audit; redaction removes the content while the
                record stays.
              </Text>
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
              ) : (
                <Text variant="caption" color="tertiary">
                  Redaction is reserved for privacy requests — it permanently clears stored content.
                </Text>
              )}
            </div>
          </CardShell>
        </div>
      </div>
    </div>
  );
}
