//! A new item, a question at a time: what it is, its price, its tax where the
//! workspace has GST, and whether stock of it is kept.

import React, { useState } from "react";
import { View } from "react-native";
import { formatMoney } from "@finops/api-client";
import { EmptyState } from "@finops/ui-native";

import { Disclosure } from "../../components/disclosure";
import { ScreenShell } from "../../components/shell";
import {
  Choices,
  Wizard,
  WizardReview,
  type WizardStep,
} from "../../components/wizard";
import {
  categoryWords,
  codeLabel,
  DescriptionField,
  FoldedTax,
  KINDS,
  NameAndCode,
  PriceFields,
  StockFields,
  stockAnswers,
  TaxFields,
  useItemForm,
  type ItemPart,
} from "./item-form";

export function NewItemWizard(): React.JSX.Element {
  const form = useItemForm(null);
  const [step, setStep] = useState<string>("what");
  // Until the country is known the step stays: nothing is lost by asking.
  const taxStep = !form.country || form.country.toUpperCase() === "IN";
  const go = (part: ItemPart) =>
    setStep(part === "tax" && !taxStep ? "price" : part);

  if (!form.maySave) {
    return (
      <ScreenShell route="/items" title="New item">
        <EmptyState icon="shield" title="Your role can't add items." />
      </ScreenShell>
    );
  }

  const next = (from: string): boolean => {
    form.forget();
    const parts: ItemPart[] =
      from === "price" && !taxStep ? ["price", "tax"] : [from as ItemPart];
    form.show(...parts);
    if (parts.some((part) => form.wrong[part])) return false;
    if (from === "stock" && form.wrong.what) {
      // Stock asks for a code in capitals.
      form.show("what");
      go("what");
      return false;
    }
    return true;
  };

  const taxRows = [
    { label: codeLabel(form.kind), value: form.hsn.trim() },
    {
      label: "Tax category",
      value: form.category && categoryWords(form.category.trim()),
    },
  ];
  const steps: WizardStep[] = [
    {
      key: "what",
      title: "What are you adding?",
      content: (
        <>
          <Choices
            options={KINDS}
            value={form.kind}
            onChange={(kind) => form.set({ kind })}
          />
          <View>
            <NameAndCode form={form} />
            <Disclosure
              label="Description"
              defaultOpen={form.description !== ""}
            >
              <DescriptionField form={form} />
            </Disclosure>
          </View>
        </>
      ),
    },
    {
      key: "price",
      title: "What does it sell for?",
      content: (
        <View>
          <PriceFields form={form} />
          {taxStep ? null : <FoldedTax form={form} />}
        </View>
      ),
    },
    ...(taxStep
      ? [
          {
            key: "tax",
            title: "How is it taxed?",
            optional: true,
            content: (
              <View>
                <TaxFields form={form} />
              </View>
            ),
          },
        ]
      : []),
    ...(form.canTrack
      ? [
          {
            key: "stock",
            title: "Do you keep stock of it?",
            // Once it is tracked its accounts have to be answered.
            optional: !form.tracking,
            content: <StockFields form={form} />,
          },
        ]
      : []),
    {
      key: "check",
      title: "All correct?",
      content: (
        <WizardReview
          onEdit={setStep}
          disabled={form.saving || form.unlinked}
          groups={[
            {
              step: "what",
              title: "Item",
              rows: [
                { label: "Name", value: form.label.trim() },
                { label: "Code", value: form.sku.trim() },
                {
                  label: "Kind",
                  value: KINDS.find((k) => k.value === form.kind)?.label,
                },
                { label: "Description", value: form.description.trim() },
              ],
            },
            {
              step: "price",
              title: "Price",
              rows: [
                {
                  label: "Default price",
                  value:
                    form.price.trim() &&
                    formatMoney(form.price.trim(), form.currency),
                },
                { label: "Unit", value: form.uom.trim().toUpperCase() },
                ...(taxStep ? [] : taxRows),
              ],
            },
            ...(taxStep ? [{ step: "tax", title: "Tax", rows: taxRows }] : []),
            ...(form.canTrack
              ? [{ step: "stock", title: "Stock", rows: stockAnswers(form) }]
              : []),
          ]}
        />
      ),
    },
  ];

  return (
    <Wizard
      title="New item"
      steps={steps}
      step={step}
      onStep={setStep}
      onNext={next}
      pending={form.saving}
      error={form.problem}
      errorTone={form.unlinked ? "warning" : "danger"}
      finish={
        form.unlinked
          ? { label: "Link to stock", onPress: form.link }
          : { label: "Create item", onPress: () => form.submit(go) }
      }
    />
  );
}
