//! Native controls with the app's words: buttons, switches, pickers, status
//! tabs and sheets.

import React from "react";
import { BottomSheet, Button, Column, Picker, Switch } from "@expo/ui";
import { SegmentedControl } from "@expo/ui/community/segmented-control";

import { useTheme } from "../theme";
import { NativeHost } from "./screen";

export function NativeButton({
  label,
  onPress,
  variant = "primary",
  disabled = false,
  testID,
}: {
  label: string;
  onPress: () => void;
  variant?: "primary" | "secondary" | "plain";
  disabled?: boolean;
  testID?: string;
}): React.JSX.Element {
  return (
    <Button
      label={label}
      onPress={onPress}
      disabled={disabled}
      testID={testID}
      variant={
        variant === "primary"
          ? "filled"
          : variant === "secondary"
            ? "outlined"
            : "text"
      }
    />
  );
}

export function NativeSwitch({
  label,
  value,
  onValueChange,
  disabled = false,
}: {
  label: string;
  value: boolean;
  onValueChange: (value: boolean) => void;
  disabled?: boolean;
}): React.JSX.Element {
  return (
    <Switch
      label={label}
      value={value}
      onValueChange={onValueChange}
      disabled={disabled}
    />
  );
}

export function NativePicker<T extends string>({
  options,
  value,
  onChange,
  disabled = false,
}: {
  options: ReadonlyArray<{ value: T; label: string }>;
  value: T;
  onChange: (value: T) => void;
  disabled?: boolean;
}): React.JSX.Element {
  return (
    <Picker selectedValue={value} onValueChange={onChange} enabled={!disabled}>
      {options.map((option) => (
        <Picker.Item
          key={option.value}
          label={option.label}
          value={option.value}
        />
      ))}
    </Picker>
  );
}

/** Status tabs above a list. A React Native view: place it outside a host. */
export function StatusTabs<T extends string>({
  options,
  value,
  onChange,
}: {
  options: ReadonlyArray<{ value: T; label: string }>;
  value: T;
  onChange: (value: T) => void;
}): React.JSX.Element {
  const { colors, resolved } = useTheme();
  return (
    <SegmentedControl
      values={options.map((option) => option.label)}
      selectedIndex={Math.max(
        0,
        options.findIndex((option) => option.value === value),
      )}
      onChange={({ nativeEvent }) => {
        const next = options[nativeEvent.selectedSegmentIndex];
        if (next) onChange(next.value);
      }}
      appearance={resolved}
      tintColor={colors.surfacePrimary}
    />
  );
}

/** A bottom sheet. Mount it anywhere; it brings its own host. */
export function NativeSheet({
  open,
  onClose,
  children,
}: {
  open: boolean;
  onClose: () => void;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <NativeHost fit>
      <BottomSheet
        isPresented={open}
        onDismiss={onClose}
        snapPoints={["half", "full"]}
      >
        <Column spacing={12}>{children}</Column>
      </BottomSheet>
    </NativeHost>
  );
}
