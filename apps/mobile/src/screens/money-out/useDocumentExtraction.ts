import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { documentApi, extractionError } from "@finops/api-client";
import { workspaceKeys } from "../../lib/query";

/** The server owns execution; a page disappearing never cancels its job. */
export function useDocumentExtraction(
  evidenceId: string,
  tenant: string,
  enabled: boolean,
  hasRun: boolean,
) {
  const client = useQueryClient();
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState("");
  const claimed = useRef(false);
  const key = [
    ...workspaceKeys.tenant(tenant),
    "document-extraction",
    evidenceId,
  ];
  const status = useQuery({
    queryKey: key,
    queryFn: ({ signal }) => documentApi.status(evidenceId, { signal }),
    enabled,
    retry: false,
    refetchInterval: (query) => {
      const state = query.state.data?.state;
      return state === "QUEUED" || state === "LEASED" ? 1500 : false;
    },
  });
  const start = useCallback(
    async (assistWithAi = false, retry = false) => {
      if (claimed.current) return;
      claimed.current = true;
      setStarting(true);
      setError("");
      try {
        await documentApi.start(
          evidenceId,
          assistWithAi,
          retry ? String(Date.now()) : "initial",
        );
        await client.invalidateQueries({ queryKey: key });
      } catch (reason) {
        setError(extractionError(reason));
      } finally {
        claimed.current = false;
        setStarting(false);
      }
    },
    [client, evidenceId, tenant],
  );
  const autoStarted = useRef("");
  useEffect(() => {
    const identity = `${tenant}:${evidenceId}`;
    if (
      !enabled ||
      status.data !== null ||
      hasRun ||
      status.isFetching ||
      autoStarted.current === identity
    )
      return;
    autoStarted.current = identity;
    void start(false);
  }, [
    enabled,
    evidenceId,
    hasRun,
    start,
    status.data,
    status.isFetching,
    tenant,
  ]);
  useEffect(() => {
    if (status.data?.state !== "SUCCEEDED") return;
    void client.invalidateQueries({
      queryKey: [
        ...workspaceKeys.tenant(tenant),
        "money-out",
        "evidence-runs",
        evidenceId,
      ],
    });
  }, [client, evidenceId, status.data?.run_id, status.data?.state, tenant]);
  return {
    start,
    job: status.data,
    working:
      starting ||
      status.data?.state === "QUEUED" ||
      status.data?.state === "LEASED",
    error:
      error ||
      (status.error ? extractionError(status.error) : "") ||
      (status.data?.state === "DEAD"
        ? status.data.last_error_reason ||
          "Extraction could not finish. Retry or enter the details from the source."
        : ""),
  };
}
