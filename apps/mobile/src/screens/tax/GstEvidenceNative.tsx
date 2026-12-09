import React, { useState } from "react";
import { View } from "react-native";
import { Button, FormField, TextField, NText } from "@finops/ui-native";
import {
  GST_ITC_CONDITIONS,
  type GstRecord,
  type GstDraft,
  formatMoney,
} from "@finops/api-client";
export function GstTreatmentNative({
  record: r,
  onChange: onRecordChange,
  disabled = false,
}: {
  record: GstRecord;
  onChange: (patch: Partial<GstRecord>) => void;
  disabled?: boolean;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const purchase = r.kind.startsWith("PURCHASE");
  const onChange = (patch: Partial<GstRecord>) => {
    if (!disabled) onRecordChange(patch);
  };
  return (
    <View>
      <Button
        disabled={disabled}
        variant="secondary"
        onPress={() => setOpen(!open)}
      >
        {open ? "Hide" : "Show"} section and credit questions
      </Button>
      {open && (
        <>
          {(
            [
              "counterparty_gstin",
              "place_of_supply",
              "invoice_value",
              "tax_rate",
            ] as const
          ).map((k) => (
            <FormField
              key={k}
              label={
                k === "counterparty_gstin"
                  ? "Supplier or customer GSTIN"
                  : k === "place_of_supply"
                    ? "Place of supply (2-digit state)"
                    : k === "tax_rate"
                      ? "GST rate (%)"
                      : "Full invoice value"
              }
            >
              <TextField
                editable={!disabled}
                value={r[k] ?? ""}
                onChangeText={(v) => onChange({ [k]: v })}
              />
            </FormField>
          ))}
          {purchase ? (
            <>
              <NText>Credit treatment</NText>
              {(["UNREVIEWED", "ELIGIBLE", "INELIGIBLE"] as const).map((v) => (
                <Button
                  disabled={disabled}
                  key={v}
                  variant="secondary"
                  onPress={() => onChange({ itc_eligibility: v })}
                >
                  {r.itc_eligibility === v ? "✓ " : ""}
                  {v.replaceAll("_", " ")}
                </Button>
              ))}
              <NText>
                Confirm each condition only when a document supports it.
              </NText>
              {Object.entries(GST_ITC_CONDITIONS).map(([k, label]) => (
                <Button
                  disabled={disabled}
                  variant="secondary"
                  key={k}
                  onPress={() =>
                    onChange({
                      itc_conditions: {
                        ...r.itc_conditions,
                        [k]: !r.itc_conditions?.[
                          k as keyof typeof GST_ITC_CONDITIONS
                        ],
                      },
                    })
                  }
                >
                  {r.itc_conditions?.[k as keyof typeof GST_ITC_CONDITIONS]
                    ? "✓ "
                    : "○ "}
                  {label}
                </Button>
              ))}
              <NText>Purchase category</NText>
              {(
                ["REGULAR", "IMPORT_SERVICES", "IMPORT_GOODS", "ISD"] as const
              ).map((v) => (
                <Button
                  disabled={disabled}
                  variant="secondary"
                  key={v}
                  onPress={() => onChange({ purchase_category: v })}
                >
                  {r.purchase_category === v ? "✓ " : ""}
                  {v.replaceAll("_", " ")}
                </Button>
              ))}
            </>
          ) : (
            <>
              <NText>Sales treatment</NText>
              {(
                [
                  "UNCLASSIFIED",
                  "DOMESTIC_TAXABLE",
                  "EXPORT_WITH_TAX",
                  "EXPORT_WITHOUT_TAX",
                  "SEZ_WITH_TAX",
                  "SEZ_WITHOUT_TAX",
                  "DEEMED_EXPORT",
                  "NIL_RATED",
                  "EXEMPT",
                  "NON_GST",
                ] as const
              ).map((v) => (
                <Button
                  disabled={disabled}
                  key={v}
                  variant="secondary"
                  onPress={() => onChange({ outward_treatment: v })}
                >
                  {r.outward_treatment === v ? "✓ " : ""}
                  {v.replaceAll("_", " ")}
                </Button>
              ))}
            </>
          )}
          {r.currency !== "INR" && (
            <>
              <NText>
                INR valuation requires the applicable rate, tax basis and
                source.
              </NText>
              {(
                [
                  "taxable_amount",
                  "cgst",
                  "sgst",
                  "igst",
                  "cess",
                  "exchange_rate",
                  "valuation_date",
                  "source_ref",
                ] as const
              ).map((k) => (
                <FormField
                  key={k}
                  label={`INR valuation: ${k.replaceAll("_", " ")}`}
                >
                  <TextField
                    editable={!disabled}
                    value={r.inr_valuation?.[k] ?? ""}
                    onChangeText={(v) =>
                      onChange({
                        inr_valuation: {
                          taxable_amount: "",
                          cgst: "",
                          sgst: "",
                          igst: "",
                          cess: "",
                          exchange_rate: "",
                          valuation_date: "",
                          source_ref: "",
                          ...r.inr_valuation,
                          confirmed: false,
                          [k]: v,
                        },
                      })
                    }
                  />
                </FormField>
              ))}
              <Button
                disabled={disabled}
                variant="secondary"
                onPress={() =>
                  onChange({
                    inr_valuation: {
                      taxable_amount: "",
                      cgst: "",
                      sgst: "",
                      igst: "",
                      cess: "",
                      exchange_rate: "",
                      valuation_date: "",
                      source_ref: "",
                      ...r.inr_valuation,
                      confirmed: !r.inr_valuation?.confirmed,
                    },
                  })
                }
              >
                {r.inr_valuation?.confirmed ? "✓" : "○"} INR valuation checked
                against source
              </Button>
            </>
          )}
          {r.reverse_charge && (
            <>
              <FormField label="Reverse-charge tax payment document">
                <TextField
                  editable={!disabled}
                  value={r.rcm_payment_ref ?? ""}
                  onChangeText={(v) => onChange({ rcm_payment_ref: v })}
                />
              </FormField>
              <Button
                disabled={disabled}
                variant="secondary"
                onPress={() => onChange({ rcm_tax_paid: !r.rcm_tax_paid })}
              >
                {r.rcm_tax_paid ? "✓" : "○"} Reverse-charge tax payment
                confirmed
              </Button>
            </>
          )}
        </>
      )}
    </View>
  );
}
export function GstSectionsNative({
  draft,
}: {
  draft: GstDraft;
}): React.JSX.Element | null {
  if (!draft.summary.sections) return null;
  return (
    <View>
      <NText>
        Purchase matches: {draft.summary.reconciliation?.matched ?? 0} matched;{" "}
        {draft.summary.reconciliation?.missing ?? 0} missing;{" "}
        {draft.summary.reconciliation?.mismatched ?? 0} different
      </NText>
      {(["gstr1", "gstr3b"] as const).map((k) => (
        <View key={k}>
          <NText>{k.toUpperCase()} review schedules</NText>
          {draft.summary.sections?.[k].map((s) => (
            <View key={s.code}>
              <NText>
                {s.code} · {s.label}
              </NText>
              {Object.entries(s.totals).map(([field, v]) => (
                <NText key={field}>
                  {field}: {formatMoney(v, "INR")}
                </NText>
              ))}
            </View>
          ))}
        </View>
      ))}
      {draft.summary.sections.unresolved.map((r, i) => (
        <NText key={i}>
          • {r.invoice_number}: {r.reason}
        </NText>
      ))}
    </View>
  );
}
