import { useEffect, useRef, useState } from "react";
import {
  blankGstRecord,
  gmailApi,
  gmailAttachments,
  gmailHeader,
  type GmailMessage,
  type GmailPart,
  type GstRecord,
} from "@finops/api-client";
import { Button } from "@finops/ui";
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
}): React.JSX.Element {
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
  return (
    <section className="lm-gst-record" aria-label="Gmail document import">
      <h4>Find documents in Gmail</h4>
      <p>
        Preview invoice emails and choose attachments to add. Gmail access is read-only. Imported
        fields stay unreviewed.
      </p>
      {!local ? (
        <p>
          Gmail connection is currently available in the local desktop app. Upload files here to
          continue.
        </p>
      ) : (
        <>
          {status?.configured === false && (
            <p>
              Gmail has not been enabled for this installation yet. Upload documents to continue.
            </p>
          )}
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
              {status?.connected ? "Reconnect Gmail" : "Connect Gmail"}
            </Button>
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => void run(async () => setStatus(await gmailApi.status()))}
            >
              Check connection
            </Button>
            {status?.connected && (
              <>
                <Button disabled={busy} onClick={() => void run(() => search())}>
                  Find this month’s documents
                </Button>
                <Button
                  variant="secondary"
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await gmailApi.disconnect();
                      setStatus({ configured: true, connected: false });
                      setMessages([]);
                    })
                  }
                >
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
              {gmailAttachments(m.payload).map((part, i) => (
                <div key={i}>
                  <Button
                    variant="secondary"
                    disabled={busy || imported.has(`${m.id}:${part.filename}`)}
                    onClick={() => void run(() => add(m, part))}
                  >
                    {imported.has(`${m.id}:${part.filename}`) ? "Added" : "Add"} {part.filename}
                  </Button>
                </div>
              ))}
            </article>
          ))}
          {page && (
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => void run(() => search(page))}
            >
              Load more emails
            </Button>
          )}
        </>
      )}
      {busy && <p role="status">Working on your Gmail request…</p>}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
