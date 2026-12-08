import { useEffect, useRef, useState } from "react";
import { Check, Link2, Plus, RefreshCw, Search, X } from "@finops/ui/icons";
import {
  blankGstRecord,
  gmailApi,
  gmailAttachments,
  gmailHeader,
  type GmailMessage,
  type GmailPart,
  type GstRecord,
} from "@finops/api-client";
import { Button, Disclosure, Skeleton } from "@finops/ui/primitives";
import { accountingApi } from "../../lib/accounting-api";
import { isLocalRuntime } from "../../lib/runtime-config";
import { queryError } from "../../lib/ui-hooks";
export function GmailImport({
  period,
  onRecords,
  onBusyChange,
}: {
  period: string;
  onRecords: (records: GstRecord[]) => void;
  onBusyChange: (busy: boolean) => void;
}): React.JSX.Element | null {
  const [status, setStatus] = useState<{ connected: boolean; configured: boolean } | null>(null);
  const [messages, setMessages] = useState<GmailMessage[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => onBusyChange(busy), [busy, onBusyChange]);
  const [authorizationUrl, setAuthorizationUrl] = useState("");
  const [page, setPage] = useState<string>();
  const [imported, setImported] = useState<Set<string>>(new Set());
  const local = isLocalRuntime();
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  useEffect(() => {
    let active = true;
    if (local)
      void gmailApi
        .status()
        .then((s) => {
          if (active) setStatus(s);
        })
        .catch((e) => {
          if (active) setError(queryError(e));
        });
    return () => {
      active = false;
    };
  }, [local]);
  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (e) {
      setError(queryError(e));
    } finally {
      setBusy(false);
    }
  }
  async function search(next?: string) {
    const found = await gmailApi.search(period, next);
    const rows = await Promise.all((found.messages ?? []).map((m) => gmailApi.message(m.id)));
    setMessages((old) => (next ? [...old, ...rows] : rows));
    setPage(found.nextPageToken);
  }
  async function add(message: GmailMessage, part: GmailPart) {
    const attachment = part.body?.attachmentId
      ? await gmailApi.attachment(message.id, part.body.attachmentId)
      : { data: part.body?.data ?? "" };
    if (!live.current) return;
    const bytes = Uint8Array.from(
      atob(attachment.data.replaceAll("-", "+").replaceAll("_", "/")),
      (c) => c.charCodeAt(0),
    );
    const object = await accountingApi.uploadMedia(
      new File([bytes], part.filename ?? "attachment", {
        type: part.mimeType ?? "application/octet-stream",
      }),
    );
    if (!live.current) return;
    const record = {
      ...blankGstRecord(),
      source_ref: `media:${object.id}`,
      origin_ref: `gmail:${message.id}:${part.filename ?? "attachment"}`,
      counterparty: gmailHeader(message, "From"),
      notes: `Gmail message ${message.id}; attachment ${part.filename}. Check the invoice date, number and amounts against the original.`,
      invoice_number: "",
    };
    onRecords([record]);
    setImported((old) => new Set([...old, `${message.id}:${part.filename}`]));
  }
  // Gmail connects only in the local desktop app, and only when it is enabled
  // for this installation. Elsewhere there is nothing to offer, so show nothing.
  if (!local || status?.configured === false) return null;
  return (
    <Disclosure summary="Find documents in Gmail">
      <div className="lm-gst-imports">
        <Button
          variant="secondary"
          disabled={busy || !status?.configured}
          onClick={() =>
            void run(async () => {
              const { authorization_url, browser_opened } = await gmailApi.connect();
              setAuthorizationUrl(browser_opened ? "" : authorization_url);
            })
          }
        >
          <Link2 aria-hidden="true" />
          {status?.connected ? "Reconnect Gmail" : "Connect Gmail"}
        </Button>
        <Button
          variant="ghost"
          disabled={busy}
          onClick={() => void run(async () => setStatus(await gmailApi.status()))}
        >
          <RefreshCw aria-hidden="true" />
          Check connection
        </Button>
        {status?.connected && (
          <>
            <Button variant="secondary" disabled={busy} onClick={() => void run(() => search())}>
              <Search aria-hidden="true" />
              Find this month’s documents
            </Button>
            <Button
              variant="ghost"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  await gmailApi.disconnect();
                  setStatus({ configured: true, connected: false });
                  setMessages([]);
                })
              }
            >
              <X aria-hidden="true" />
              Disconnect Gmail
            </Button>
          </>
        )}
      </div>
      {authorizationUrl && (
        <a href={authorizationUrl} target="_blank" rel="noreferrer">
          Continue with Google in your browser
        </a>
      )}
      {messages.map((m) => (
        <article key={m.id} className="lm-gst-record">
          <strong>{gmailHeader(m, "Subject") || "Email"}</strong>
          <p>{gmailHeader(m, "From")}</p>
          <p>{m.snippet}</p>
          {gmailAttachments(m.payload).map((part, i) => {
            const done = imported.has(`${m.id}:${part.filename}`);
            return (
              <div key={i}>
                <Button
                  variant="secondary"
                  disabled={busy || done}
                  onClick={() => void run(() => add(m, part))}
                >
                  {done ? <Check aria-hidden="true" /> : <Plus aria-hidden="true" />}
                  {done ? "Added" : "Add"} {part.filename}
                </Button>
              </div>
            );
          })}
        </article>
      ))}
      {page && (
        <Button variant="secondary" disabled={busy} onClick={() => void run(() => search(page))}>
          Load more emails
        </Button>
      )}
      {busy && (
        <div role="status" aria-label="Checking email" className="flex flex-col gap-2">
          <Skeleton className="h-11 w-full" />
          <Skeleton className="h-11 w-full" />
        </div>
      )}
      {error && <p role="alert">{error}</p>}
    </Disclosure>
  );
}
