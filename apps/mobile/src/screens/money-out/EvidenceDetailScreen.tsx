import React from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams } from "expo-router";

import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  ErrorState,
  ListRow,
  NText,
  useTheme,
} from "@finops/ui-native";

import {
  moneyOutReads,
  setEvidenceHold,
  submissionKey,
  verifyEvidenceLink,
} from "../../lib/money-out";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

const RUN_STATUS_TONES: Record<
  string,
  "neutral" | "accent" | "success" | "warning" | "danger"
> = {
  COMPLETED: "success",
  PARTIAL: "warning",
  FAILED: "danger",
};

const LINK_STATUS_TONES: Record<
  string,
  "neutral" | "accent" | "success" | "warning" | "danger"
> = {
  ASSERTED: "accent",
  VERIFIED: "success",
  SUPERSEDED: "neutral",
};

/** screen.evidence — "Follow the evidence": versions, extraction runs, and
 * the finance records this object supports. */
export function EvidenceDetailScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const { id: raw } = useLocalSearchParams<{ id: string }>();
  const evidenceId = decodeURIComponent(raw ?? "");
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const object = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "evidence",
      evidenceId,
    ],
    queryFn: () => moneyOutReads.getEvidenceObject(evidenceId),
    staleTime: stale.feed,
  });
  const versions = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "evidence-versions",
      evidenceId,
    ],
    queryFn: () => moneyOutReads.listEvidenceVersions(evidenceId),
    staleTime: stale.feed,
    enabled: !!object.data,
  });
  const runs = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "evidence-runs",
      evidenceId,
    ],
    queryFn: () => moneyOutReads.listExtractionRuns(evidenceId),
    staleTime: stale.feed,
    enabled: !!object.data,
  });
  const links = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "evidence-links",
      evidenceId,
    ],
    queryFn: () => moneyOutReads.listEvidenceLinks(evidenceId),
    staleTime: stale.feed,
    enabled: !!object.data,
  });

  const refresh = async () => {
    await queryClient.invalidateQueries({
      queryKey: [
        ...workspaceKeys.tenant(tenant),
        "money-out",
        "evidence",
        evidenceId,
      ],
    });
    await object.refetch();
    await links.refetch();
  };

  if (object.error) {
    return (
      <ScreenShell title="Follow the evidence">
        <ErrorState
          title="Couldn't load the object"
          body={queryError(object.error)}
          onRetry={() => void object.refetch()}
        />
      </ScreenShell>
    );
  }
  if (!object.data) {
    return (
      <ScreenShell title="Follow the evidence">
        <NText variant="body" color={colors.textSecondary}>
          {object.isLoading ? "Loading…" : "Object not found."}
        </NText>
      </ScreenShell>
    );
  }

  const doc = object.data;
  const linkRows = links.data?.links ?? [];
  const runRows = runs.data?.runs ?? [];
  const versionRows = versions.data?.versions ?? [];

  return (
    <ScreenShell title="Follow the evidence">
      <NText variant="body" color={colors.textSecondary}>
        Everything this document supports — the chain stays immutable.
      </NText>
      {doc.legal_hold ? (
        <Badge tone="warning">Legal hold</Badge>
      ) : doc.redacted_at ? (
        <Badge tone="danger">Redacted</Badge>
      ) : (
        <Badge tone="neutral">Recorded</Badge>
      )}
      <CardShell
        title="The object"
        subtitle={doc.document_type.replace(/_/g, " ")}
      >
        <ListRow title="Origin" subtitle={doc.origin_channel} />
        <ListRow
          title="Received"
          subtitle={doc.received_at ? shortDate(doc.received_at) : "—"}
        />
        <ListRow title="Retention" subtitle={doc.retention_class} />
        <ListRow title="Encryption" subtitle={doc.encryption_status} />
        <ListRow
          title="Checksum"
          subtitle={`${doc.checksum_sha256.slice(0, 12)}…`}
        />
        <NText variant="caption" color={colors.textTertiary}>
          Object {doc.evidence_id.slice(0, 8)}… · scan {doc.scan_status}
        </NText>
      </CardShell>
      <CardShell title="Versions" subtitle="Every byte revision is kept">
        {versionRows.length === 0 ? (
          <EmptyState
            title="No versions"
            body="The vault holds no revisions yet."
          />
        ) : (
          versionRows.map((version) => (
            <ListRow
              key={version.version_id}
              icon="file"
              title={`Version ${version.version_no}`}
              subtitle={`${version.size_bytes != null ? `${version.size_bytes} bytes` : "size unknown"} · ${shortDate(version.created_at ?? "")}`}
            />
          ))
        )}
      </CardShell>
      <CardShell
        title="Extraction runs"
        subtitle="What each parser read — reviewed or pending"
      >
        {runRows.length === 0 ? (
          <EmptyState
            title="No extractions yet"
            body="Extraction runs land here once the document is parsed."
          />
        ) : (
          runRows.map((run) => (
            <ListRow
              key={run.run_id}
              icon="sparkles"
              title={`${run.parser_name} ${run.parser_version}`}
              subtitle={`${run.model_name ?? "no model"} · ${shortDate(run.created_at ?? "")}`}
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
      <CardShell
        title="Linked records"
        subtitle="The finance objects this evidence supports"
      >
        {linkRows.length === 0 ? (
          <EmptyState
            title="Nothing linked yet"
            body="Links appear here as bills, claims, and invoices consume the document."
          />
        ) : (
          linkRows.map((link) => (
            <ListRow
              key={link.link_id}
              icon="receipt"
              title={`${link.target_kind} ${link.target_id.slice(0, 8)}…`}
              subtitle={`${link.link_kind} · ${shortDate(link.created_at ?? "")}`}
              status={{
                label: link.status,
                tone: LINK_STATUS_TONES[link.status] ?? "neutral",
              }}
              trailingTop={
                link.status === "ASSERTED" ? (
                  <Button
                    variant="ghost"
                    size="sm"
                    onPress={async () => {
                      await verifyEvidenceLink(
                        link.link_id,
                        submissionKey("evidence.verify_link", {
                          linkId: link.link_id,
                        }),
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
        <NText variant="small" color={colors.textSecondary}>
          A legal hold freezes this object for audit; redaction removes the
          content while the record stays.
        </NText>
        <Button
          variant="secondary"
          onPress={async () => {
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
          block
        >
          {doc.legal_hold ? "Release the hold" : "Place a legal hold"}
        </Button>
        {doc.redacted_at ? (
          <NText variant="caption" color={colors.textTertiary}>
            Redacted {shortDate(doc.redacted_at ?? "")}
            {doc.redaction_reason ? ` — ${doc.redaction_reason}` : ""}
          </NText>
        ) : (
          <NText variant="caption" color={colors.textTertiary}>
            Redaction is reserved for privacy requests — it permanently clears
            stored content.
          </NText>
        )}
      </CardShell>
    </ScreenShell>
  );
}
