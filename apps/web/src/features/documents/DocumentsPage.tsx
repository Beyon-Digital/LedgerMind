import { useRef, useState } from "react";
import { useInfiniteQuery, useQueryClient } from "@tanstack/react-query";

import {
  Button,
  DataCard,
  PageHeader,
  RecordRow,
  Surface,
  Text,
} from "@finops/ui";
import { accountingApi, type MediaObject } from "../../lib/accounting-api";
import { invalidateMediaWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";

/** DocumentsPage — the media vault: keyset-paged listing, byte-exact
 * upload, blob download. */
export function DocumentsPage(): React.JSX.Element {
  const inputRef = useRef<HTMLInputElement>(null);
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
  const upload = async (file: File | undefined) => {
    if (!file) return;
    setBusy(true);
    setNotice("");
    try {
      await accountingApi.uploadMedia(file);
      // Targeted invalidation — refetch the vault list only.
      await invalidateMediaWrites(queryClient, tenant);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : "Upload failed.");
    } finally {
      setBusy(false);
    }
  };
  const download = async (object: MediaObject) => {
    try {
      const { blob, name } = await accountingApi.downloadMedia(object.id);
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement("a");
      anchor.href = url;
      anchor.download = object.original_filename ?? name;
      anchor.click();
      URL.revokeObjectURL(url);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : "Download failed.");
    }
  };
  return (
    <div className="lm-page">
      <PageHeader
        title="Documents"
        subtitle="Invoices, receipts, and statements stay attached to the work they explain."
        actions={
          <>
            <input
              ref={inputRef}
              type="file"
              hidden
              onChange={(event) => void upload(event.target.files?.[0])}
            />
            <Button icon="upload" onClick={() => inputRef.current?.click()} loading={busy}>
              Upload document
            </Button>
          </>
        }
      />
      {notice ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12 }} role="alert">
          <Text variant="small" color="primary">
            {notice}
          </Text>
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
              onClick={() => void media.fetchNextPage()}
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
            <RecordRow
              key={object.id}
              icon="file"
              title={name}
              subtitle={`${Math.max(1, Math.round(object.size_bytes / 1024))} KB · ${shortDate(object.created_at)}`}
              status={{
                label: (object.content_type.split("/").at(-1) ?? "file").toUpperCase(),
                tone: "neutral",
              }}
              onClick={() => void download(object)}
            />
          );
        })}
      </DataCard>
    </div>
  );
}
