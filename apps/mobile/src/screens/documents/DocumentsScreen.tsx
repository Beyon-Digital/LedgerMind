import React, { useState } from "react";
import { useInfiniteQuery, useQueryClient } from "@tanstack/react-query";
import { Button, DataCard, ListRow, Surface, NText, useTheme } from "@finops/ui-native";

import { accountingApi, type MediaObject } from "../../lib/api";
import { pickDocument, shareDocument, uploadDocument } from "../../lib/documents";
import { invalidateMediaWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

export function DocumentsScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const queryClient = useQueryClient();
  const tenant = useActiveTenant();
  const media = useInfiniteQuery({
    queryKey: workspaceKeys.media(tenant),
    staleTime: stale.media,
    queryFn: ({ pageParam, signal }) =>
      accountingApi.mediaPage({ cursor: pageParam, limit: 100, signal }),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const objects = media.data?.pages.flatMap((page) => page.objects) ?? [];
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");

  const upload = async () => {
    const picked = await pickDocument();
    if (!picked) return;
    setBusy(true);
    setNotice("");
    try {
      await uploadDocument(picked);
      await invalidateMediaWrites(queryClient, tenant);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : "Upload failed.");
    } finally {
      setBusy(false);
    }
  };

  const download = async (object: MediaObject) => {
    try {
      await shareDocument(object);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : "Download failed.");
    }
  };

  return (
    <ScreenShell title="Documents">
      <Button icon="upload" onPress={() => void upload()} loading={busy} block>
        Upload document
      </Button>
      {notice ? (
        <Surface tone="secondary" bordered={false} style={{ padding: 12 }}>
          <NText variant="small" color={colors.textPrimary}>
            {notice}
          </NText>
        </Surface>
      ) : null}
      <DataCard
        title="Document vault"
        subtitle="Recent files"
        loading={media.isLoading}
        error={media.error ? { message: queryError(media.error) } : null}
        onRetry={() => void media.refetch()}
        empty={{
          title: "The vault is empty",
          body: "Upload a document to keep it attached to this workspace.",
        }}
        footer={
          media.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void media.fetchNextPage()}
              loading={media.isFetchingNextPage}
            >
              Load more documents
            </Button>
          ) : undefined
        }
      >
        {objects.map((object) => {
          const name =
            object.original_filename ?? object.object_key.split("/").at(-1) ?? object.id;
          return (
            <ListRow
              key={object.id}
              icon="file"
              title={name}
              subtitle={`${Math.max(1, Math.round(object.size_bytes / 1024))} KB · ${shortDate(object.created_at)}`}
              status={{
                label: (object.content_type.split("/").at(-1) ?? "file").toUpperCase(),
                tone: "neutral",
              }}
              onPress={() => void download(object)}
            />
          );
        })}
      </DataCard>
    </ScreenShell>
  );
}
