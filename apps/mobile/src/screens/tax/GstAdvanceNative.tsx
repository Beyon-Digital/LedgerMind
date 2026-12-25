import React, { useEffect, useRef, useState } from "react";
import { View } from "react-native";
import {
  blankGstAdvance,
  requestJson,
  type GstAdvance,
  type GstDraft,
  type GstRecord,
  formatMoney,
} from "@finops/api-client";
import {
  Button,
  CardShell,
  FormField,
  NText,
  TextField,
  Checkbox,
} from "@finops/ui-native";
import { DateField } from "../../components/date-field";
import { useDocumentSource } from "../../components/document-source";
import { uploadDocument } from "../../lib/documents";
import { queryError } from "../../lib/ui-hooks";

const REGISTRATION = {
  UNKNOWN: "Not checked yet",
  PENDING: "GST registration pending",
  UNREGISTERED: "Not GST registered",
  REGISTERED: "GST registered",
} as const;
const SUPPLY = {
  UNKNOWN: "Choose goods or services",
  GOODS: "Goods",
  SERVICES: "Services",
} as const;
const DISPOSITION = {
  UNREVIEWED: "Needs review",
  OUTSTANDING: "No invoice issued for this advance this month",
  SAME_PERIOD_INVOICE: "Covered by an invoice issued this month",
} as const;
function Choice({
  value,
  options,
  disabled,
  onSelect,
}: {
  value: string;
  options: Readonly<Record<string, string>>;
  disabled: boolean;
  onSelect: (value: string) => void;
}): React.JSX.Element {
  return (
    <View>
      {Object.entries(options).map(([key, label]) => (
        <Button
          key={key}
          disabled={disabled}
          variant="secondary"
          onPress={() => onSelect(key)}
        >
          {value === key ? "✓ " : "○ "}
          {label}
        </Button>
      ))}
    </View>
  );
}

export function GstAdvanceAddNative({
  advances,
  disabled = false,
  recordCount = 0,
  onChange,
}: {
  advances: GstAdvance[];
  recordCount?: number;
  disabled?: boolean;
  onChange: (rows: GstAdvance[]) => void;
}): React.JSX.Element {
  return (
    <CardShell
      icon="money-in"
      title="Received money before issuing an invoice?"
    >
      <NText>
        Keep client advances separate from sales invoices. Check the payment,
        supply and tax details.
      </NText>
      <Button
        variant="secondary"
        disabled={disabled || advances.length + recordCount >= 100}
        onPress={() => onChange([...advances, blankGstAdvance()])}
      >
        Add an advance (no invoice yet)
      </Button>
      {advances.length + recordCount >= 100 && (
        <NText>This draft already has 100 invoice and advance entries.</NText>
      )}
      <NText>{advances.length} advances recorded</NText>
    </CardShell>
  );
}

export function GstAdvanceNative({
  advances,
  invoices,
  period,
  disabled = false,
  onChange,
  onBusyChange,
}: {
  advances: GstAdvance[];
  invoices: GstRecord[];
  period: string;
  disabled?: boolean;
  onChange: (rows: GstAdvance[]) => void;
  onBusyChange?: (busy: boolean) => void;
}): React.JSX.Element | null {
  const [selected, setSelected] = useState<number | null>(null);
  const [taxOpen, setTaxOpen] = useState(false);
  const [error, setError] = useState("");
  const source = useDocumentSource("Document");
  const [sourceText, setSourceText] = useState("");
  const [textSource, setTextSource] = useState("");
  const live = useRef(true);
  const currentAdvances = useRef(advances);
  currentAdvances.current = advances;
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  if (advances.length === 0) return null;
  function edit(index: number, patch: Partial<GstAdvance>) {
    if (!disabled)
      onChange(
        advances.map((a, i) =>
          i === index
            ? { ...a, ...patch, reviewed: patch.reviewed ?? false }
            : a,
        ),
      );
  }
  async function attach(index: number) {
    if (disabled) return;
    onBusyChange?.(true);
    setError("");
    try {
      const file = await source.choose();
      if (!file || !live.current) return;
      if (currentAdvances.current !== advances)
        throw new Error(
          "The draft changed. Attach the document to the latest draft.",
        );
      const media = await uploadDocument(file);
      if (live.current && currentAdvances.current !== advances)
        throw new Error(
          "The draft changed while attaching the document. The original is retained in Documents; attach it again to the latest draft.",
        );
      if (live.current) {
        onChange(
          advances.map((a, i) =>
            i === index
              ? { ...a, source_ref: `media:${media.id}`, reviewed: false }
              : a,
          ),
        );
        setSourceText("");
      }
    } catch (e) {
      if (live.current) setError(queryError(e));
    } finally {
      if (live.current) onBusyChange?.(false);
    }
  }
  async function read(source: string) {
    if (disabled) return;
    onBusyChange?.(true);
    setError("");
    try {
      const id = source.slice(6);
      const result = await requestJson<{ extraction: { text: string } }>(
        `/api/v1/media/${encodeURIComponent(id)}/extract`,
        { method: "POST" },
      );
      if (live.current) {
        setTextSource(source);
        setSourceText(
          result.extraction.text.length > 12000
            ? result.extraction.text.slice(0, 12000) +
                "\n[Preview shows the first 12,000 characters. Review the full original in Documents.]"
            : result.extraction.text,
        );
      }
    } catch (e) {
      if (live.current) setError(queryError(e));
    } finally {
      if (live.current) onBusyChange?.(false);
    }
  }
  return (
    <View style={{ gap: 12 }}>
      <NText>Advances received</NText>
      <NText>
        A client’s pending GSTIN does not settle the tax treatment. Leave
        missing amounts and dates blank.
      </NText>
      {advances.map((a, i) => (
        <CardShell
          icon="money-in"
          key={i}
          title={`Advance ${i + 1} · ${a.counterparty || "Client details needed"}`}
        >
          <NText>
            {a.reviewed ? "Reviewed" : "Needs review"}
            {a.excluded ? " · Excluded" : ""}
          </NText>
          <Button
            disabled={disabled}
            variant="secondary"
            onPress={() => {
              setSelected(selected === i ? null : i);
              setTaxOpen(false);
              setSourceText("");
            }}
          >
            {selected === i ? "Hide" : "Review"} advance {i + 1}
          </Button>
          {selected === i && (
            <>
              {(
                [
                  ["counterparty", "Client name"],
                  ["payment_date", "Payment date"],
                  ["gross_amount", "Amount received"],
                  ["currency", "Advance currency"],
                  ["counterparty_gstin", "Client GSTIN, if available"],
                  [
                    "receipt_voucher_number",
                    "Receipt voucher number, if issued",
                  ],
                  ["source_ref", "Payment source reference"],
                ] as const
              ).map(([field, label]) => (
                <FormField key={field} label={label}>
                  {field === "payment_date" ? (
                    <DateField
                      label={`${label} advance ${i + 1}`}
                      disabled={disabled}
                      required={false}
                      value={a.payment_date}
                      onChange={(payment_date) => edit(i, { payment_date })}
                    />
                  ) : (
                    <TextField
                      editable={!disabled}
                      accessibilityLabel={`${label} advance ${i + 1}`}
                      value={a[field]}
                      onChangeText={(value) =>
                        edit(i, {
                          [field]:
                            field === "currency" ||
                            field === "counterparty_gstin"
                              ? value.toUpperCase()
                              : value,
                        })
                      }
                    />
                  )}
                </FormField>
              ))}
              <NText>Payment is for</NText>
              <Choice
                disabled={disabled}
                value={a.supply_kind}
                options={SUPPLY}
                onSelect={(value) =>
                  edit(i, {
                    supply_kind: value as GstAdvance["supply_kind"],
                    domestic_taxable_confirmed: false,
                  })
                }
              />
              <NText>Client GST registration</NText>
              <Choice
                disabled={disabled}
                value={a.registration_status}
                options={REGISTRATION}
                onSelect={(value) =>
                  edit(i, {
                    registration_status:
                      value as GstAdvance["registration_status"],
                  })
                }
              />
              <Button
                variant="secondary"
                disabled={disabled}
                onPress={() => void attach(i)}
              >
                Attach payment document
              </Button>
              {a.source_ref.startsWith("media:") && (
                <Button
                  variant="secondary"
                  disabled={disabled}
                  onPress={() => void read(a.source_ref)}
                >
                  Read payment document
                </Button>
              )}
              {sourceText && textSource === a.source_ref && (
                <NText>{sourceText}</NText>
              )}
              <Button
                variant="secondary"
                disabled={disabled}
                onPress={() => setTaxOpen(!taxOpen)}
              >
                {taxOpen ? "Hide" : "Show"} advance tax and invoice questions
              </Button>
              {taxOpen && (
                <>
                  <NText>
                    Check whether the received amount includes GST before
                    entering taxable value and tax.
                  </NText>
                  <Choice
                    disabled={disabled}
                    value={a.disposition}
                    options={DISPOSITION}
                    onSelect={(value) =>
                      edit(i, {
                        disposition: value as GstAdvance["disposition"],
                        linked_invoice_source_ref:
                          value === "SAME_PERIOD_INVOICE"
                            ? a.linked_invoice_source_ref
                            : "",
                      })
                    }
                  />
                  {a.disposition === "SAME_PERIOD_INVOICE" && (
                    <>
                      <NText>Invoice that includes this advance</NText>
                      {invoices
                        .filter(
                          (r) =>
                            r.kind === "SALE" &&
                            !r.excluded &&
                            r.document_date.startsWith(period),
                        )
                        .map((r) => (
                          <Button
                            key={r.source_ref}
                            variant="secondary"
                            disabled={disabled}
                            onPress={() =>
                              edit(i, {
                                linked_invoice_source_ref: r.source_ref,
                              })
                            }
                          >
                            {a.linked_invoice_source_ref === r.source_ref
                              ? "✓ "
                              : "○ "}
                            {r.invoice_number || "Invoice number needed"} ·{" "}
                            {r.counterparty}
                          </Button>
                        ))}
                    </>
                  )}
                  {(
                    [
                      [
                        "place_of_supply",
                        "Place of supply (2-digit state code)",
                      ],
                      ["tax_rate", "GST rate (%)"],
                      ["taxable_amount", `Taxable advance (${a.currency})`],
                      ["cgst", `CGST (${a.currency})`],
                      ["sgst", `SGST (${a.currency})`],
                      ["igst", `IGST (${a.currency})`],
                      ["cess", `Cess (${a.currency})`],
                    ] as const
                  ).map(([field, label]) => (
                    <FormField key={field} label={label}>
                      <TextField
                        editable={!disabled}
                        accessibilityLabel={`${label} advance ${i + 1}`}
                        value={a[field]}
                        onChangeText={(value) => edit(i, { [field]: value })}
                      />
                    </FormField>
                  ))}
                  {a.supply_kind === "SERVICES" && (
                    <Checkbox
                      disabled={disabled}
                      checked={Boolean(a.domestic_taxable_confirmed)}
                      onCheckedChange={(domestic_taxable_confirmed) =>
                        edit(i, { domestic_taxable_confirmed })
                      }
                      label="I checked that this is a taxable domestic service"
                    />
                  )}
                </>
              )}
              <FormField label="Advance review notes">
                <TextField
                  multiline
                  editable={!disabled}
                  accessibilityLabel={`Advance review notes ${i + 1}`}
                  value={a.notes}
                  onChangeText={(notes) => edit(i, { notes })}
                />
              </FormField>
              <Button
                disabled={disabled}
                variant="secondary"
                onPress={() => edit(i, { excluded: !a.excluded })}
              >
                {a.excluded ? "Include" : "Exclude"} advance {i + 1}
              </Button>
              <Button
                disabled={disabled}
                variant="secondary"
                onPress={() => edit(i, { reviewed: !a.reviewed })}
              >
                {a.reviewed
                  ? "Mark advance for review"
                  : "I checked the payment document and supply details"}
              </Button>
            </>
          )}
        </CardShell>
      ))}
      {error && <NText accessibilityRole="alert">{error}</NText>}
      {source.sheet}
    </View>
  );
}

export function GstAdvanceSummaryNative({
  draft,
}: {
  draft: GstDraft;
}): React.JSX.Element | null {
  const review = draft.summary.advance_review;
  if (!review || review.rows.length === 0) return null;
  return (
    <View>
      <NText>
        Advances: {review.included} included in schedules ·{" "}
        {review.needs_review} need review · {review.linked_invoices} linked to
        invoices
      </NText>
      {review.rows.map((row, i) => (
        <View key={i}>
          <NText>
            {row.counterparty || `Advance ${i + 1}`}: {row.reason}
          </NText>
          {row.documentation_issues?.map((issue) => (
            <NText key={issue}>{issue}</NText>
          ))}
          {row.totals &&
            Object.entries(row.totals).map(([field, value]) => (
              <NText key={field}>
                {field}: {formatMoney(value, "INR")}
              </NText>
            ))}
        </View>
      ))}
    </View>
  );
}
