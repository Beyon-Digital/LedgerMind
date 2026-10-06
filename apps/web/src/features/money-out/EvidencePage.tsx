import { useInfiniteQuery } from "@tanstack/react-query";

import { Button, DataCard, PageHeader, RecordRow } from "@finops/ui";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { moneyOutReads } from "./api";

/** Evidence vault list — every recorded object, newest first. Entry point
 * for `screen.evidence` ("Follow the evidence"). */
export function EvidencePage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const objects = useInfiniteQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence"],
    staleTime: stale.feed,
    queryFn: ({ pageParam }) =>
      moneyOutReads.listEvidenceObjects({ cursor: pageParam || undefined, limit: 50 }),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const items = objects.data?.pages.flatMap((page) => page.objects) ?? [];

  return (
    <div className="lm-page">
      <PageHeader
        title="Evidence"
        subtitle="The vault behind every bill, expense, and tax record."
        actions={
          <Button icon="upload" onClick={() => navigate("/app/money/documents/new")}>
            Add a document
          </Button>
        }
      />
      <DataCard
        title="Recorded objects"
        subtitle={`${items.length} shown`}
        loading={objects.isLoading}
        error={objects.error ? { message: queryError(objects.error) } : null}
        onRetry={() => void objects.refetch()}
        empty={{
          title: "No evidence yet",
          body: "Documents land here once you upload them — recordings stay immutable.",
          action: (
            <Button icon="upload" onClick={() => navigate("/app/money/documents/new")}>
              Add a document
            </Button>
          ),
        }}
        footer={
          objects.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void objects.fetchNextPage()}
              loading={objects.isFetchingNextPage}
            >
              Load more
            </Button>
          ) : undefined
        }
      >
        {items.map((object) => (
          <RecordRow
            key={object.evidence_id}
            icon="file"
            title={object.document_type.replace(/_/g, " ")}
            subtitle={`${object.origin_channel} · ${shortDate(object.received_at ?? object.created_at ?? undefined)}`}
            status={
              object.legal_hold
                ? { label: "Legal hold", tone: "warning" }
                : object.redacted_at
                  ? { label: "Redacted", tone: "danger" }
                  : { label: "Recorded", tone: "neutral" }
            }
            trailingTop={object.retention_class}
            onClick={() => navigate(`/app/money/evidence/${object.evidence_id}`)}
          />
        ))}
      </DataCard>
    </div>
  );
}
