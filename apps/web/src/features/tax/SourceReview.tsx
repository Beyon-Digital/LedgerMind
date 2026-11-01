import { useEffect, useRef, useState } from "react";
import { requestJson, suggestGstFields, type GstRecord } from "@finops/api-client";
import { Button } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { queryError } from "../../lib/ui-hooks";
export function SourceReview({
  source,
  onFields,
}: {
  source: string;
  onFields?: (patch: Partial<GstRecord>) => void;
}): React.JSX.Element | null {
  const id = /^media:([a-f0-9-]{36})$/i.exec(source)?.[1];
  const [url, setUrl] = useState("");
  const [text, setText] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [fields, setFields] = useState<Partial<GstRecord>>({});
  const epoch = useRef(0);
  const activeSource = useRef(source);
  activeSource.current = source;
  useEffect(() => {
    epoch.current += 1;
    setText("");
    setFields({});
    setError("");
    setUrl("");
    setBusy(false);
    return () => {
      epoch.current += 1;
    };
  }, [source]);
  useEffect(
    () => () => {
      if (url) URL.revokeObjectURL(url);
    },
    [url],
  );
  if (!id) return null;
  function begin() {
    const request = ++epoch.current;
    setBusy(true);
    setError("");
    return () => epoch.current === request && activeSource.current === source;
  }
  async function preview() {
    const current = begin();
    try {
      const result = await accountingApi.downloadMedia(id!);
      if (!current()) return;
      if (!/\.(pdf|png|jpe?g)$/i.test(result.name))
        throw new Error("Preview supports PDF and images. Review other files in Documents.");
      const type = /\.pdf$/i.test(result.name)
        ? "application/pdf"
        : /\.png$/i.test(result.name)
          ? "image/png"
          : "image/jpeg";
      setUrl(URL.createObjectURL(new Blob([result.blob], { type })));
    } catch (e) {
      if (current()) setError(queryError(e));
    } finally {
      if (current()) setBusy(false);
    }
  }
  async function extract() {
    const current = begin();
    try {
      const result = await requestJson<{ extraction: { text: string } }>(
        `/api/v1/media/${encodeURIComponent(id!)}/extract`,
        { method: "POST" },
      );
      if (!current()) return;
      setFields(suggestGstFields(result.extraction.text));
      setText(
        result.extraction.text || "No readable text was detected. Check the original document.",
      );
    } catch (e) {
      if (current()) setError(queryError(e));
    } finally {
      if (current()) setBusy(false);
    }
  }
  async function cloudSuggestions() {
    const current = begin();
    try {
      const result = await requestJson<{
        suggestions: { fields: Array<{ field: string; value: string; source_text: string }> };
      }>(`/api/v1/media/${encodeURIComponent(id!)}/suggest-fields`, {
        method: "POST",
        body: JSON.stringify({ allow_cloud: true }),
      });
      if (!current()) return;
      const allowed = [
        "invoice_number",
        "document_date",
        "counterparty",
        "counterparty_gstin",
        "currency",
        "taxable_amount",
        "cgst",
        "sgst",
        "igst",
        "cess",
      ];
      const patch: Partial<GstRecord> = { reviewed: false };
      for (const field of result.suggestions.fields)
        if (allowed.includes(field.field)) Object.assign(patch, { [field.field]: field.value });
      setFields(patch);
    } catch (e) {
      if (current()) setError(queryError(e));
    } finally {
      if (current()) setBusy(false);
    }
  }
  return (
    <section aria-label="Original document">
      <div className="lm-gst-imports">
        <Button variant="secondary" disabled={busy} onClick={() => void preview()}>
          View original
        </Button>
        <Button variant="secondary" disabled={busy} onClick={() => void extract()}>
          Read document text
        </Button>
      </div>
      <details>
        <summary>Use configured cloud extraction</summary>
        <p>
          This sends this document’s extracted text to your configured AI provider. Suggestions
          still require review.
        </p>
        <Button variant="secondary" disabled={busy} onClick={() => void cloudSuggestions()}>
          Send text for field suggestions
        </Button>
      </details>
      {onFields && Object.keys(fields).some((k) => k !== "reviewed" && k !== "notes") && (
        <div className="lm-tax-card">
          <h5>Suggested fields · check against the original</h5>
          <dl>
            {Object.entries(fields)
              .filter(([k]) => k !== "reviewed")
              .map(([k, v]) => (
                <div key={k}>
                  <dt>{k.replaceAll("_", " ")}</dt>
                  <dd>{String(v)}</dd>
                </div>
              ))}
          </dl>
          <Button
            variant="secondary"
            disabled={busy}
            onClick={() => {
              onFields(fields);
              setFields({});
            }}
          >
            Use these fields for review
          </Button>
        </div>
      )}
      {url && (
        <iframe
          src={url}
          title="Original document preview"
          sandbox=""
          style={{ width: "100%", height: 420, border: 0 }}
        />
      )}
      {text && <pre className="lm-gst-source-text">{text}</pre>}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
