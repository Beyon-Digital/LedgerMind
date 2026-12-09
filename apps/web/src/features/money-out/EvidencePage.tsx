import { useInfiniteQuery } from "@tanstack/react-query";
import { Upload } from "@finops/ui/icons";

import { Button, DataCard, EmptyState, PageHeader, RecordRow } from "@finops/ui";
import { HeaderAction } from "../../app/HeaderAction";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { moneyOutReads } from "./api";
import { documentTypeIcon } from "./rowIcons";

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
        title="Documents"
        actions={
          <HeaderAction
            icon={Upload}
            label="Add a document"
            primary
            onClick={() => navigate("/app/money/documents/new")}
          />
        }
      />
      <DataCard
        icon="documents"
        title="Recorded objects"
        subtitle={items.length > 0 ? `${items.length} shown` : undefined}
        loading={objects.isLoading}
        error={objects.error ? { message: queryError(objects.error) } : null}
        onRetry={() => void objects.refetch()}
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
        {items.length === 0 ? <EmptyState icon="documents" title="No documents yet" /> : null}
        {items.map((object) => (
          <RecordRow
            key={object.evidence_id}
            icon={documentTypeIcon(object.document_type)}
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
