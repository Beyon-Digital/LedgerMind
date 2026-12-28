//! Turning on a tax registration: where, its number, and a last look.

import React, { useState } from "react";
import { FormField, NText, TextField, useTheme } from "@finops/ui-native";

import type { CommandState } from "../../components/command-sheet";
import { SearchPicker } from "../../components/search-picker";
import {
  Choices,
  Wizard,
  WizardReview,
  type WizardStep,
} from "../../components/wizard";
import type { EnableOption } from "../../lib/setup-commands";

/** A list longer than this is searched, not read. */
const FEW = 6;

export function RegistrationWizard({
  options,
  picked,
  onPick,
  number,
  onNumber,
  command,
  onExit,
}: {
  options: readonly EnableOption[];
  picked: string;
  onPick: (value: string) => void;
  number: string;
  onNumber: (number: string) => void;
  command: CommandState;
  onExit: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [step, setStep] = useState("where");
  const chosen = options.find((option) => option.value === picked);
  const label = chosen?.pack.registration_label ?? "Registration number";
  // While a try may have been recorded, trying again sends the same thing.
  const locked = command.pending || command.unknown;
  const choices = options.map((option) => ({
    value: option.value,
    label: option.label,
  }));
  const steps: WizardStep[] = [
    {
      key: "where",
      title: "Where are you registered?",
      ready: chosen !== undefined,
      content:
        options.length <= FEW ? (
          <Choices
            options={choices}
            value={picked || null}
            onChange={onPick}
            disabled={locked}
          />
        ) : (
          <FormField label="Registration">
            <SearchPicker
              label="Registration"
              placeholder="Choose one"
              value={picked}
              options={choices}
              onChange={onPick}
              disabled={locked}
            />
          </FormField>
        ),
    },
    {
      key: "number",
      title: `What is your ${label}?`,
      optional: !number.trim(),
      content: (
        <FormField
          label={label}
          hint={chosen?.pack.registration_hint ?? "You can add it later"}
        >
          <TextField
            accessibilityLabel="Registration number"
            autoCapitalize="characters"
            autoCorrect={false}
            autoFocus
            editable={!locked}
            value={number}
            onChangeText={onNumber}
          />
        </FormField>
      ),
    },
    {
      key: "check",
      title: "Turn it on?",
      content: (
        <>
          <WizardReview
            disabled={locked}
            onEdit={setStep}
            groups={[
              {
                step: "where",
                title: "Registration",
                rows: [{ label: "For", value: chosen?.label }],
              },
              {
                step: "number",
                title: label,
                rows: [{ label: "Number", value: number.trim() }],
              },
            ]}
          />
          {chosen?.pack.approximate ? (
            <NText variant="small" color={colors.textSecondary}>
              These are base rates. Local rates may differ.
            </NText>
          ) : null}
        </>
      ),
    },
  ];
  return (
    <Wizard
      title="New registration"
      steps={steps}
      step={step}
      onStep={setStep}
      pending={command.pending}
      error={command.error}
      errorTone={command.unknown ? "warning" : "danger"}
      finish={{
        label: command.unknown ? "Try again" : "Turn on",
        onPress: command.start,
      }}
      onExit={onExit}
    />
  );
}
