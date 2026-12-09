import React from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";

import { Button, DataCard, ListRow } from "@finops/ui-native";

import { moneyOutReads } from "../../lib/money-out";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { documentTypeIcon } from "../../lib/row-icons";

/** Evidence vault list — every recorded object, newest first. */
export function EvidenceScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const objects = useInfiniteQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence"],
    staleTime: stale.feed,
    queryFn: ({ pageParam }) =>
      moneyOutReads.listEvidenceObjects({
        cursor: pageParam || undefined,
        limit: 50,
      }),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const items = objects.data?.pages.flatMap((page) => page.objects) ?? [];

  return (
    <ScreenShell route="/money/evidence" title="Documents">
      <Button
        icon="upload"
        onPress={() => router.push("/money/documents/new" as never)}
        block
      >
        Add a document
      </Button>
      <DataCard
        icon="documents"
        title="Recorded objects"
        subtitle={`${items.length} shown`}
        loading={objects.isLoading}
        error={objects.error ? { message: queryError(objects.error) } : null}
        onRetry={() => void objects.refetch()}
        empty={{
          title: "No documents yet",
          body: "Documents land here once you upload them — recordings stay immutable.",
        }}
        footer={
          objects.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void objects.fetchNextPage()}
              loading={objects.isFetchingNextPage}
            >
              Load more
            </Button>
          ) : undefined
        }
      >
        {items.map((object) => (
          <ListRow
            key={object.evidence_id}
            icon={documentTypeIcon(object.document_type)}
            title={object.document_type.replace(/_/g, " ")}
            subtitle={`${object.origin_channel} · ${shortDate(object.received_at ?? object.created_at ?? "")}`}
            status={
              object.legal_hold
                ? { label: "Legal hold", tone: "warning" }
                : object.redacted_at
                  ? { label: "Redacted", tone: "danger" }
                  : { label: "Recorded", tone: "neutral" }
            }
            trailingTop={object.retention_class}
            onPress={() =>
              router.push(`/money/evidence/${object.evidence_id}` as never)
            }
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}
