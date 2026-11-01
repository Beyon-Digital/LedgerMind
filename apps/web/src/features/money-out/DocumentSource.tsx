import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { documentApi, downloadRaw, type DocumentSourceBinding } from "@finops/api-client";
import { Button, Text } from "@finops/ui";

export function DocumentSource({
  binding,
  tenant,
}: {
  binding: DocumentSourceBinding;
  tenant: string;
}) {
  const [expanded, setExpanded] = useState(() => window.matchMedia("(min-width: 768px)").matches);
  useEffect(() => {
    const media = window.matchMedia("(min-width: 768px)");
    const change = () => setExpanded(media.matches);
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, []);
  return (
    <details open={expanded} onToggle={(event) => setExpanded(event.currentTarget.open)}>
      <summary style={{ cursor: "pointer", padding: "12px 0", color: "var(--lm-accent-strong)" }}>
        View original document
      </summary>
      {expanded ? (
        <SourceContent
          key={`${binding.evidenceId}:${binding.evidenceVersionId ?? "original"}`}
          binding={binding}
          tenant={tenant}
        />
      ) : null}
    </details>
  );
}

function SourceContent({ binding, tenant }: { binding: DocumentSourceBinding; tenant: string }) {
  const [url, setUrl] = useState("");
  const source = useQuery({
    queryKey: [
      "lm",
      tenant,
      "document-source",
      binding.evidenceId,
      binding.evidenceVersionId ?? "original",
      binding.originalMediaId,
    ],
    queryFn: async ({ signal }) => {
      return downloadRaw(await documentApi.sourceMedia(binding, { signal }), { signal });
    },
    staleTime: Infinity,
    gcTime: 60_000,
  });
  useEffect(() => {
    if (!source.data) return;
    const next = URL.createObjectURL(
      new Blob([source.data.bytes], { type: source.data.contentType }),
    );
    setUrl(next);
    return () => URL.revokeObjectURL(next);
  }, [source.data]);
  if (source.error)
    return (
      <div>
        <Text variant="small" role="alert">
          The original could not load. Your review is still available.
          {source.error instanceof Error ? ` ${source.error.message}` : ""}
        </Text>
        <Button variant="secondary" onClick={() => void source.refetch()}>
          Retry original
        </Button>
      </div>
    );
  if (!url || !source.data)
    return (
      <Text variant="small" role="status">
        Loading the original document…
      </Text>
    );
  const mime = source.data.contentType.split(";")[0]?.trim().toLowerCase() ?? "";
  return (
    <div style={{ display: "grid", gap: 12 }}>
      {mime === "application/pdf" ? (
        <object
          data={url}
          type="application/pdf"
          width="100%"
          height="480"
          aria-label="Original PDF"
        >
          <Text variant="small">Use Download original to view this PDF.</Text>
        </object>
      ) : /^image\/(png|jpeg|webp|gif|bmp)$/.test(mime) ? (
        <img
          src={url}
          alt="Original uploaded document"
          style={{ width: "100%", maxHeight: 480, objectFit: "contain" }}
        />
      ) : (
        <Text variant="small">Download the original to view this file type.</Text>
      )}
      <a href={url} download={source.data.name}>
        Download original
      </a>
    </div>
  );
}
