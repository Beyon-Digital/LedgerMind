//! Money a client paid before any invoice, a question at a time. The amount
//! received and the tax inside it are asked apart, because one is a fact and
//! the other a decision; nothing is worked out or filled in for the person.

import React, { useState } from "react";
import { View } from "react-native";
import {
  Button,
  Checkbox,
  FormField,
  ListRow,
  NText,
  Switch,
  TextField,
  useTheme,
} from "@finops/ui-native";
import {
  requestJson,
  stateLabel,
  type GstAdvance,
  type GstRecord,
} from "@finops/api-client";

import { CurrencyCodePicker } from "../../components/business-pickers";
import { DateField } from "../../components/date-field";
import { useDocumentSource } from "../../components/document-source";
import {
  Choices,
  Wizard,
  WizardReview,
  type WizardStep,
} from "../../components/wizard";
import { uploadDocument } from "../../lib/documents";
import { queryError } from "../../lib/ui-hooks";
import { amountWords, confirmLeave } from "./GstRecordWizard";
import { AmountField, StatePicker, TaxSplit } from "./gst-fields";
import {
  CLIENT_REGISTRATIONS,
  DISPOSITIONS,
  SUPPLIES,
  labelFor,
} from "./gst-words";

/** As much of a document's text as is shown; the original has all of it. */
const SHOWN_TEXT = 12_000;

export function GstAdvanceWizard({
  advance,
  invoices,
  period,
  onSave,
  onRemove,
  onExit,
}: {
  advance: GstAdvance;
  invoices: readonly GstRecord[];
  period: string;
  onSave: (advance: GstAdvance) => void;
  /** For one that was only just added. */
  onRemove?: () => void;
  onExit: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [a, setA] = useState(advance);
  const [step, setStep] = useState("payment");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [text, setText] = useState("");
  const source = useDocumentSource("Payment document");
  const edit = (patch: Partial<GstAdvance>) => {
    setA((old) => ({ ...old, ...patch }));
    setError(null);
  };
  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (reason) {
      setError(queryError(reason));
    } finally {
      setBusy(false);
    }
  };
  const attach = () =>
    run(async () => {
      const file = await source.choose();
      if (!file) return;
      const media = await uploadDocument(file);
      edit({ source_ref: `media:${media.id}` });
      setText("");
    });
  const read = () =>
    run(async () => {
      const id = a.source_ref.slice(6);
      const result = await requestJson<{ extraction: { text: string } }>(
        `/api/v1/media/${encodeURIComponent(id)}/extract`,
        { method: "POST" },
      );
      setText(result.extraction.text);
    });

  const attached = a.source_ref.startsWith("media:");
  const billed = a.disposition === "SAME_PERIOD_INVOICE";
  const mine = invoices.filter(
    (r) =>
      r.kind === "SALE" && !r.excluded && r.document_date.startsWith(period),
  );
  const linked = mine.find((r) => r.source_ref === a.linked_invoice_source_ref);
  const steps: WizardStep[] = [
    {
      key: "payment",
      title: "Who paid you, and how much?",
      content: (
        <View>
          <FormField label="Client">
            <TextField
              accessibilityLabel="Client"
              value={a.counterparty}
              onChangeText={(counterparty) => edit({ counterparty })}
            />
          </FormField>
          <AmountField
            label="Amount received"
            value={a.gross_amount}
            onChange={(gross_amount) => edit({ gross_amount })}
          />
          <CurrencyCodePicker
            value={a.currency}
            onChange={(currency) => edit({ currency })}
          />
          <FormField label="Day it arrived">
            <DateField
              label="Day it arrived"
              required={false}
              value={a.payment_date}
              onChange={(payment_date) => edit({ payment_date })}
            />
          </FormField>
        </View>
      ),
    },
    {
      key: "client",
      title: "Is the client registered for GST?",
      content: (
        <>
          <Choices
            options={CLIENT_REGISTRATIONS}
            value={a.registration_status}
            onChange={(registration_status) => edit({ registration_status })}
          />
          {a.registration_status === "REGISTERED" ||
          a.registration_status === "PENDING" ||
          a.counterparty_gstin ? (
            <FormField label="Client’s GSTIN" hint="If they have it">
              <TextField
                accessibilityLabel="Client’s GSTIN"
                autoCapitalize="characters"
                autoCorrect={false}
                value={a.counterparty_gstin}
                onChangeText={(gstin) =>
                  edit({ counterparty_gstin: gstin.toUpperCase() })
                }
              />
            </FormField>
          ) : null}
        </>
      ),
    },
    {
      key: "supply",
      title: "What is the money for?",
      content: (
        <>
          <Choices
            options={SUPPLIES}
            value={a.supply_kind}
            onChange={(supply_kind) =>
              edit({ supply_kind, domestic_taxable_confirmed: false })
            }
          />
          <StatePicker
            label="Place of supply"
            value={a.place_of_supply}
            onChange={(place_of_supply) => edit({ place_of_supply })}
          />
        </>
      ),
    },
    {
      key: "invoice",
      title: "Have you invoiced it?",
      content: (
        <>
          <Choices
            options={DISPOSITIONS}
            value={a.disposition}
            onChange={(disposition) =>
              edit({
                disposition,
                ...(disposition === "SAME_PERIOD_INVOICE"
                  ? {}
                  : { linked_invoice_source_ref: "" }),
              })
            }
          />
          {billed ? (
            <FormField
              label="Which invoice?"
              hint={mine.length ? undefined : "Add the invoice first"}
            >
              <Choices
                options={mine.map((r) => ({
                  value: r.source_ref,
                  label: r.invoice_number || "No number yet",
                  detail: r.counterparty || undefined,
                }))}
                value={a.linked_invoice_source_ref}
                onChange={(linked_invoice_source_ref) =>
                  edit({ linked_invoice_source_ref })
                }
              />
            </FormField>
          ) : null}
        </>
      ),
    },
    {
      key: "tax",
      title: "How much of it is tax?",
      content: (
        <View>
          <AmountField
            label="Value before tax"
            value={a.taxable_amount}
            onChange={(taxable_amount) => edit({ taxable_amount })}
          />
          <AmountField
            label="GST rate (%)"
            value={a.tax_rate}
            onChange={(tax_rate) => edit({ tax_rate })}
          />
          <TaxSplit value={a} onChange={edit} />
          {a.supply_kind === "SERVICES" ? (
            <Checkbox
              checked={Boolean(a.domestic_taxable_confirmed)}
              onCheckedChange={(domestic_taxable_confirmed) =>
                edit({ domestic_taxable_confirmed })
              }
              label="It is a taxable service within India"
            />
          ) : null}
        </View>
      ),
    },
    {
      key: "proof",
      title: "Do you have the payment document?",
      optional: true,
      content: (
        <>
          <ListRow
            icon="document"
            title={attached ? "Document attached" : "No document yet"}
            status={attached ? { label: "Added", tone: "success" } : undefined}
          />
          <Button
            variant="secondary"
            icon="upload"
            disabled={busy}
            onPress={() => void attach()}
          >
            {attached ? "Replace it" : "Add the document"}
          </Button>
          {attached ? (
            <Button variant="ghost" disabled={busy} onPress={() => void read()}>
              Show its text
            </Button>
          ) : null}
          {text ? (
            <NText variant="small" color={colors.textSecondary} selectable>
              {text.length > SHOWN_TEXT
                ? `${text.slice(0, SHOWN_TEXT)}\n\nThe rest is in the original, in Documents.`
                : text}
            </NText>
          ) : null}
          <FormField label="Receipt voucher number" hint="If you gave one">
            <TextField
              accessibilityLabel="Receipt voucher number"
              autoCorrect={false}
              value={a.receipt_voucher_number}
              onChangeText={(receipt_voucher_number) =>
                edit({ receipt_voucher_number })
              }
            />
          </FormField>
          {attached ? null : (
            <FormField label="Payment reference">
              <TextField
                accessibilityLabel="Payment reference"
                autoCorrect={false}
                value={a.source_ref}
                onChangeText={(source_ref) => edit({ source_ref })}
              />
            </FormField>
          )}
        </>
      ),
    },
    {
      key: "check",
      title: "Is this right?",
      content: (
        <>
          <WizardReview
            onEdit={setStep}
            groups={[
              {
                step: "payment",
                title: "Payment",
                rows: [
                  { label: "Client", value: a.counterparty },
                  {
                    label: "Received",
                    value: amountWords(a.gross_amount, a.currency),
                  },
                  { label: "On", value: a.payment_date },
                ],
              },
              {
                step: "supply",
                title: "GST",
                rows: [
                  { label: "For", value: labelFor(SUPPLIES, a.supply_kind) },
                  {
                    label: "Registered",
                    value: labelFor(
                      CLIENT_REGISTRATIONS,
                      a.registration_status,
                    ),
                  },
                  {
                    label: "Place of supply",
                    value: a.place_of_supply && stateLabel(a.place_of_supply),
                  },
                  {
                    label: "Invoiced",
                    value:
                      linked?.invoice_number ||
                      labelFor(DISPOSITIONS, a.disposition),
                  },
                ],
              },
              {
                step: "tax",
                title: "Tax in it",
                rows: [
                  {
                    label: "Before tax",
                    value: amountWords(a.taxable_amount, a.currency),
                  },
                  { label: "CGST", value: amountWords(a.cgst, a.currency) },
                  { label: "SGST", value: amountWords(a.sgst, a.currency) },
                  { label: "IGST", value: amountWords(a.igst, a.currency) },
                  { label: "Cess", value: amountWords(a.cess, a.currency) },
                ],
              },
            ]}
          />
          <FormField label="Notes" hint="Optional">
            <TextField
              multiline
              accessibilityLabel="Notes"
              value={a.notes}
              onChangeText={(notes) => edit({ notes })}
            />
          </FormField>
          <Switch
            label="Leave it out of this return"
            checked={a.excluded}
            onCheckedChange={(excluded) => edit({ excluded })}
          />
          <Button
            variant="ghost"
            onPress={() => onSave({ ...a, reviewed: false })}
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
    <>
      <Wizard
        title={a.counterparty || "Advance"}
        steps={steps}
        step={step}
        onStep={setStep}
        pending={busy}
        error={error}
        finish={{
          label: "I checked it",
          onPress: () => onSave({ ...a, reviewed: true }),
        }}
        onExit={() =>
          confirmLeave(JSON.stringify(a) !== JSON.stringify(advance), onExit)
        }
      />
      {source.sheet}
    </>
  );
}
