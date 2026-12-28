//! One bill, invoice or credit note of the GST papers, a question at a time.
//! It works on its own copy: nothing changes in the papers until it is saved,
//! and only a person says it was checked against the original.

import React, { useState } from "react";
import { Alert, View } from "react-native";
import {
  Button,
  Checkbox,
  FormField,
  Notice,
  Switch,
  TextField,
} from "@finops/ui-native";
import {
  GST_ITC_CONDITIONS,
  formatMoney,
  requestJson,
  stateLabel,
  suggestGstFields,
  type GstRecord,
} from "@finops/api-client";

import { DateField } from "../../components/date-field";
import { Disclosure } from "../../components/disclosure";
import { CurrencyCodePicker } from "../../components/business-pickers";
import { SearchPicker } from "../../components/search-picker";
import {
  Choices,
  Wizard,
  WizardReview,
  type WizardStep,
} from "../../components/wizard";
import { queryError } from "../../lib/ui-hooks";
import { AmountField, StatePicker, TaxSplit } from "./gst-fields";
import {
  CATEGORIES,
  CREDITS,
  KINDS,
  KIND_NAMES,
  TREATMENTS,
  labelFor,
  monthTitle,
} from "./gst-words";

type Condition = keyof typeof GST_ITC_CONDITIONS;
type Rupees = NonNullable<GstRecord["inr_valuation"]>;
const NO_RUPEES: Rupees = {
  taxable_amount: "",
  cgst: "",
  sgst: "",
  igst: "",
  cess: "",
  exchange_rate: "",
  valuation_date: "",
  source_ref: "",
  confirmed: false,
};

/** Leaves a page with something typed on it only when the person says so. */
export function confirmLeave(changed: boolean, leave: () => void): void {
  if (!changed) return leave();
  Alert.alert("Leave without saving?", undefined, [
    { text: "Keep editing", style: "cancel" },
    { text: "Leave", style: "destructive", onPress: leave },
  ]);
}

/** An amount as it reads, or as it was typed when it is not one yet. */
export function amountWords(amount: string, currency: string): string {
  if (!amount) return "";
  return /^-?\d+(\.\d{1,4})?$/.test(amount)
    ? formatMoney(amount, currency || "INR")
    : amount;
}

export function GstRecordWizard({
  record,
  period,
  onSave,
  onRemove,
  onExit,
}: {
  record: GstRecord;
  period: string;
  onSave: (record: GstRecord) => void;
  /** For one that was only just added. */
  onRemove?: () => void;
  onExit: () => void;
}): React.JSX.Element {
  const [r, setR] = useState(record);
  const [step, setStep] = useState("kind");
  const [reading, setReading] = useState(false);
  const [read, setRead] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const edit = (patch: Partial<GstRecord>) => {
    setR((old) => ({ ...old, ...patch }));
    setError(null);
  };
  const rupees = r.inr_valuation ?? NO_RUPEES;
  const value = (patch: Partial<Rupees>) =>
    edit({ inr_valuation: { ...rupees, confirmed: false, ...patch } });
  const purchase = r.kind.startsWith("PURCHASE");
  const foreign = r.currency !== "INR";
  const fromFile = r.source_ref.startsWith("media:");
  const conditions = Object.values(r.itc_conditions ?? {}).filter(Boolean);
  const outside = r.document_date !== "" && !r.document_date.startsWith(period);

  const suggest = async () => {
    setReading(true);
    setError(null);
    try {
      const id = r.source_ref.slice(6);
      const result = await requestJson<{ extraction: { text: string } }>(
        `/api/v1/media/${encodeURIComponent(id)}/extract`,
        { method: "POST" },
      );
      edit(suggestGstFields(result.extraction.text));
      setRead(true);
    } catch (reason) {
      setError(queryError(reason));
    } finally {
      setReading(false);
    }
  };

  const steps: WizardStep[] = [
    {
      key: "kind",
      title: "What is this?",
      content: (
        <>
          <Choices
            options={KINDS}
            value={r.kind}
            onChange={(kind) => edit({ kind })}
          />
          {fromFile ? (
            read ? (
              <Notice tone="info">
                Filled in from the document. Check each value.
              </Notice>
            ) : (
              <Button
                variant="secondary"
                icon="sparkles"
                loading={reading}
                disabled={reading}
                onPress={() => void suggest()}
              >
                Read it for me
              </Button>
            )
          ) : null}
        </>
      ),
    },
    {
      key: "document",
      title: purchase ? "Who is it from?" : "Who is it to?",
      content: (
        <View>
          <FormField label={purchase ? "Supplier" : "Customer"}>
            <TextField
              accessibilityLabel={purchase ? "Supplier" : "Customer"}
              value={r.counterparty}
              onChangeText={(counterparty) => edit({ counterparty })}
            />
          </FormField>
          <FormField label="Document number">
            <TextField
              accessibilityLabel="Document number"
              autoCapitalize="characters"
              autoCorrect={false}
              value={r.invoice_number}
              onChangeText={(invoice_number) => edit({ invoice_number })}
            />
          </FormField>
          <FormField label="Date on it">
            <DateField
              label="Date on it"
              required={false}
              value={r.document_date}
              onChange={(document_date) => edit({ document_date })}
            />
          </FormField>
          {outside ? (
            <Notice tone="warning">
              {`Not in ${monthTitle(period)}, so it is left out of the totals.`}
            </Notice>
          ) : null}
        </View>
      ),
    },
    {
      key: "amount",
      title: "How much is it?",
      content: (
        <View>
          <CurrencyCodePicker
            value={r.currency}
            onChange={(currency) => edit({ currency })}
          />
          <AmountField
            label="Value before tax"
            value={r.taxable_amount}
            onChange={(taxable_amount) => edit({ taxable_amount })}
          />
          <AmountField
            label="Full value"
            hint="With tax, as printed"
            value={r.invoice_value}
            onChange={(invoice_value) => edit({ invoice_value })}
          />
        </View>
      ),
    },
    {
      key: "tax",
      title: "What tax is on it?",
      content: (
        <View>
          <AmountField
            label="GST rate (%)"
            value={r.tax_rate}
            onChange={(tax_rate) => edit({ tax_rate })}
          />
          <TaxSplit value={r} onChange={edit} />
        </View>
      ),
    },
    ...(foreign
      ? [
          {
            key: "rate",
            title: "What rate turns it into rupees?",
            content: (
              <View>
                <AmountField
                  label="Exchange rate"
                  value={rupees.exchange_rate}
                  onChange={(exchange_rate) => value({ exchange_rate })}
                />
                <FormField label="Date of the rate">
                  <DateField
                    label="Date of the rate"
                    required={false}
                    value={rupees.valuation_date}
                    onChange={(valuation_date) => value({ valuation_date })}
                  />
                </FormField>
                <FormField label="Where the rate is from">
                  <TextField
                    accessibilityLabel="Where the rate is from"
                    value={rupees.source_ref}
                    onChangeText={(source_ref) => value({ source_ref })}
                  />
                </FormField>
              </View>
            ),
          },
          {
            key: "rupees",
            title: "How much is that in rupees?",
            content: (
              <View>
                <AmountField
                  label="Value before tax (₹)"
                  value={rupees.taxable_amount}
                  onChange={(taxable_amount) => value({ taxable_amount })}
                />
                <TaxSplit value={rupees} onChange={value} />
                <Checkbox
                  checked={rupees.confirmed}
                  onCheckedChange={(confirmed) => value({ confirmed })}
                  label="I checked these against the source"
                />
              </View>
            ),
          },
        ]
      : []),
    {
      key: "treatment",
      title: purchase ? "How did you buy it?" : "What kind of sale is it?",
      content: (
        <View>
          <FormField label={purchase ? "Bought" : "Sale"}>
            {purchase ? (
              <SearchPicker
                label="Bought"
                placeholder="Choose one"
                value={r.purchase_category ?? ""}
                options={[...CATEGORIES]}
                onChange={(next) =>
                  edit({
                    purchase_category: next as GstRecord["purchase_category"],
                  })
                }
              />
            ) : (
              <SearchPicker
                label="Sale"
                placeholder="Choose one"
                value={r.outward_treatment ?? ""}
                options={[...TREATMENTS]}
                onChange={(next) =>
                  edit({
                    outward_treatment: next as GstRecord["outward_treatment"],
                  })
                }
              />
            )}
          </FormField>
          <FormField
            label={purchase ? "Supplier’s GSTIN" : "Customer’s GSTIN"}
            hint="If they have one"
          >
            <TextField
              accessibilityLabel={
                purchase ? "Supplier’s GSTIN" : "Customer’s GSTIN"
              }
              autoCapitalize="characters"
              autoCorrect={false}
              value={r.counterparty_gstin ?? ""}
              onChangeText={(counterparty_gstin) =>
                edit({ counterparty_gstin })
              }
            />
          </FormField>
          <StatePicker
            label="Place of supply"
            value={r.place_of_supply}
            onChange={(place_of_supply) => edit({ place_of_supply })}
          />
          <Switch
            label="Reverse charge"
            checked={r.reverse_charge}
            onCheckedChange={(reverse_charge) => edit({ reverse_charge })}
          />
          {r.reverse_charge ? (
            <View style={{ marginTop: 14 }}>
              <FormField label="Payment document for the tax">
                <TextField
                  accessibilityLabel="Payment document for the tax"
                  value={r.rcm_payment_ref ?? ""}
                  onChangeText={(rcm_payment_ref) => edit({ rcm_payment_ref })}
                />
              </FormField>
              <Checkbox
                checked={Boolean(r.rcm_tax_paid)}
                onCheckedChange={(rcm_tax_paid) => edit({ rcm_tax_paid })}
                label="The tax has been paid"
              />
            </View>
          ) : null}
        </View>
      ),
    },
    ...(purchase
      ? [
          {
            key: "credit",
            title: "Can you claim the tax back?",
            content: (
              <>
                <Choices
                  options={CREDITS}
                  value={r.itc_eligibility ?? "UNREVIEWED"}
                  onChange={(itc_eligibility) => edit({ itc_eligibility })}
                />
                {r.itc_eligibility === "ELIGIBLE" || conditions.length > 0 ? (
                  <FormField
                    label="What you have checked"
                    hint="Only what a document supports"
                  >
                    {(
                      Object.entries(GST_ITC_CONDITIONS) as [
                        Condition,
                        string,
                      ][]
                    ).map(([key, label]) => (
                      <Checkbox
                        key={key}
                        label={label}
                        checked={Boolean(r.itc_conditions?.[key])}
                        onCheckedChange={(on) =>
                          edit({
                            itc_conditions: { ...r.itc_conditions, [key]: on },
                          })
                        }
                      />
                    ))}
                  </FormField>
                ) : null}
              </>
            ),
          },
        ]
      : []),
    {
      key: "check",
      title: "Does it match the original?",
      content: (
        <>
          <WizardReview
            onEdit={setStep}
            groups={[
              {
                step: "document",
                title: KIND_NAMES[r.kind],
                rows: [
                  { label: "Name", value: r.counterparty },
                  { label: "Number", value: r.invoice_number },
                  { label: "Date", value: r.document_date },
                ],
              },
              {
                step: "tax",
                title: "Amounts",
                rows: [
                  {
                    label: "Before tax",
                    value: amountWords(r.taxable_amount, r.currency),
                  },
                  { label: "CGST", value: amountWords(r.cgst, r.currency) },
                  { label: "SGST", value: amountWords(r.sgst, r.currency) },
                  { label: "IGST", value: amountWords(r.igst, r.currency) },
                  { label: "Cess", value: amountWords(r.cess, r.currency) },
                ],
              },
              {
                step: "treatment",
                title: "GST",
                rows: [
                  {
                    label: purchase ? "Bought" : "Sale",
                    value: purchase
                      ? labelFor(CATEGORIES, r.purchase_category)
                      : labelFor(TREATMENTS, r.outward_treatment),
                  },
                  { label: "GSTIN", value: r.counterparty_gstin },
                  {
                    label: "Place of supply",
                    value: r.place_of_supply && stateLabel(r.place_of_supply),
                  },
                  {
                    label: "Reverse charge",
                    value: r.reverse_charge ? "Yes" : "",
                  },
                  {
                    label: "Claim the tax",
                    value: purchase
                      ? labelFor(CREDITS, r.itc_eligibility)
                      : undefined,
                  },
                ],
              },
            ]}
          />
          {outside ? (
            <Notice tone="warning">
              {`Not in ${monthTitle(period)}, so it is left out of the totals.`}
            </Notice>
          ) : null}
          <Disclosure label="Notes and source" defaultOpen={Boolean(r.notes)}>
            <FormField label="Notes">
              <TextField
                multiline
                accessibilityLabel="Notes"
                value={r.notes}
                onChangeText={(notes) => edit({ notes })}
              />
            </FormField>
            <FormField label="Source">
              <TextField
                accessibilityLabel="Source"
                editable={!fromFile}
                value={r.source_ref}
                onChangeText={(source_ref) => edit({ source_ref })}
              />
            </FormField>
          </Disclosure>
          <Switch
            label="Leave it out of this return"
            checked={r.excluded}
            onCheckedChange={(excluded) => edit({ excluded })}
          />
          <Button
            variant="ghost"
            onPress={() => onSave({ ...r, reviewed: false })}
          >
            Save and check later
          </Button>
          {onRemove ? (
            <Button variant="ghost" onPress={onRemove}>
              Remove
            </Button>
          ) : null}
        </>
      ),
    },
  ];
  return (
    <Wizard
      title={r.counterparty || KIND_NAMES[r.kind]}
      steps={steps}
      step={step}
      onStep={setStep}
      error={error}
      finish={{
        label: "I checked it",
        onPress: () => onSave({ ...r, reviewed: true }),
      }}
      onExit={() =>
        confirmLeave(JSON.stringify(r) !== JSON.stringify(record), onExit)
      }
    />
  );
}
