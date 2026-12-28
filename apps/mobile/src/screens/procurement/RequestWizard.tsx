//! Asking for a purchase: what is needed, then when and why, then all of it
//! before it is sent. The screen holds the request, so what was typed and the
//! key of a try with no answer outlive a closed wizard.

import React, { useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { formatMoney } from "@finops/api-client";
import { FormField, TextField } from "@finops/ui-native";

import { CurrencyCodePicker } from "../../components/business-pickers";
import { DateField } from "../../components/date-field";
import { Wizard, WizardReview } from "../../components/wizard";
import { useEntryKey } from "../../lib/attempt-key";
import { recorded } from "../../lib/finance";
import { orderRefusal } from "../../lib/purchase-orders";
import { invalidateLedgerWrites } from "../../lib/query";
import { recoveryRoute } from "../../lib/settings";
import { useActiveTenant } from "../../lib/ui-hooks";
import { createRequisition, fmtDate } from "../../lib/workbench";

const isUuid = (v: string) =>
  /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(
    v.trim(),
  );

export function useRequest({
  bookId,
  onClose,
  onSubmitted,
}: {
  bookId: string | null;
  onClose: () => void;
  onSubmitted: (requisitionId: string | null) => void;
}) {
  const router = useRouter();
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const entry = useEntryKey("requisition");
  const [typed, setTyped] = useState({
    currency: "INR",
    description: "",
    quantity: "1",
    unitPrice: "",
    neededBy: "",
    justification: "",
  });
  const set = (patch: Partial<typeof typed>) =>
    setTyped((old) => ({ ...old, ...patch }));
  const { currency, description, quantity, unitPrice } = typed;
  const { neededBy, justification } = typed;
  const [step, setStep] = useState("what");
  const [error, setError] = useState("");

  const submit = useMutation({
    meta: { success: "Request sent" },
    mutationFn: async () => {
      const book_id = bookId ?? "";
      return recorded(
        await createRequisition(
          {
            book_id,
            currency: currency.trim(),
            needed_by: neededBy.trim() || null,
            justification: justification.trim() || null,
            lines: [
              {
                line_kind: "GOODS",
                description: description.trim(),
                quantity: quantity.trim(),
                estimated_unit_price: unitPrice.trim() || "0.0000",
              },
            ],
          },
          entry.key(),
          // The command claim binds the book through the `x-book-id` header.
          { headers: { "x-book-id": book_id } },
        ),
      );
    },
    onSuccess: (result) => {
      entry.settle();
      const receipt = result.receipt;
      const ids = [
        ((receipt?.business_ids ?? {}) as Record<string, unknown>)
          .requisition_id,
        ((receipt?.result ?? {}) as Record<string, unknown>).requisition_id,
        ...(result.effects ?? []).map((e) => e.target),
      ];
      const requisitionId = ids.find(
        (v): v is string => typeof v === "string" && isUuid(v),
      );
      onSubmitted(requisitionId ?? null);
      onClose();
      set({ description: "", justification: "" });
      setStep("what");
      void invalidateLedgerWrites(queryClient, tenant);
    },
    onError: (e) => {
      setError(orderRefusal(e, "The request was not sent."));
      const recovery = recoveryRoute(e, {
        operation: "procurement.requisition.create",
        idempotencyKey: entry.held() ?? "",
        back: "/procurement",
      });
      entry.settle(e);
      if (recovery) {
        // Back from the recovery screen is the list, not a form already sent.
        onClose();
        router.push(recovery as never);
      }
    },
  });

  return {
    ...typed,
    set,
    step,
    setStep,
    error,
    setError,
    sending: submit.isPending,
    send: () => {
      setError("");
      submit.mutate();
    },
    complete: Boolean(
      currency.trim().length === 3 && description.trim() && quantity.trim(),
    ),
  };
}

export function RequestWizard({
  request,
  onExit,
}: {
  request: ReturnType<typeof useRequest>;
  onExit: () => void;
}): React.JSX.Element {
  const { currency, unitPrice, neededBy, set } = request;
  return (
    <Wizard
      title="Purchase request"
      step={request.step}
      onStep={request.setStep}
      onNext={() => request.setError("")}
      onExit={onExit}
      pending={request.sending}
      error={request.error || null}
      finish={{ label: "Request", onPress: request.send }}
      steps={[
        {
          key: "what",
          title: "What do you need?",
          ready: request.complete,
          content: (
            <View>
              <FormField label="Item">
                <TextField
                  value={request.description}
                  onChangeText={(description) => set({ description })}
                  placeholder="e.g. 20 packing cartons"
                />
              </FormField>
              <FormField label="Quantity">
                <TextField
                  value={request.quantity}
                  onChangeText={(quantity) => set({ quantity })}
                  placeholder="1"
                  keyboardType="decimal-pad"
                />
              </FormField>
              <FormField label="Estimated unit price">
                <TextField
                  value={unitPrice}
                  onChangeText={(price) => set({ unitPrice: price })}
                  placeholder="Optional"
                  keyboardType="decimal-pad"
                />
              </FormField>
              <CurrencyCodePicker
                value={currency}
                onChange={(code) => set({ currency: code })}
              />
            </View>
          ),
        },
        {
          key: "why",
          title: "When and why?",
          optional: true,
          content: (
            <View>
              <FormField label="Needed by">
                <DateField
                  label="Needed by"
                  value={neededBy}
                  onChange={(iso) => set({ neededBy: iso })}
                  placeholder="Choose a date"
                  required={false}
                />
              </FormField>
              <FormField label="Reason">
                <TextField
                  value={request.justification}
                  onChangeText={(justification) => set({ justification })}
                  placeholder="Why this purchase"
                  multiline
                />
              </FormField>
            </View>
          ),
        },
        {
          key: "check",
          title: "All correct?",
          content: (
            <WizardReview
              disabled={request.sending}
              onEdit={request.setStep}
              groups={[
                {
                  step: "what",
                  title: "Purchase",
                  rows: [
                    { label: "Item", value: request.description.trim() },
                    { label: "Quantity", value: request.quantity.trim() },
                    {
                      label: "Estimated unit price",
                      value:
                        unitPrice.trim() &&
                        formatMoney(unitPrice.trim(), currency),
                    },
                    { label: "Currency", value: currency },
                  ],
                },
                {
                  step: "why",
                  title: "When and why",
                  rows: [
                    {
                      label: "Needed by",
                      value: neededBy && fmtDate(neededBy),
                    },
                    { label: "Reason", value: request.justification.trim() },
                  ],
                },
              ]}
            />
          ),
        },
      ]}
    />
  );
}
