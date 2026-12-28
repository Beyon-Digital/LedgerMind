import React from "react";

import { NText, SearchField } from "../atoms";
import { ListRow } from "../molecules";
import { useTheme } from "../theme";
import type { ComboboxOption } from "./combobox";
import { Sheet } from "./sheet";

export interface ChoiceSheetProps {
  open: boolean;
  title: string;
  /** The options that match `query`, in order. */
  options: readonly ComboboxOption[];
  value: string | null;
  query: string;
  onQuery: (query: string) => void;
  searchPlaceholder: string;
  emptyText: string;
  /** The row that empties the field, when there is one. */
  clearLabel?: string;
  onChoose: (value: string | null) => void;
  onClose: () => void;
}

/** The list a `Combobox` opens. iOS has its own (`choice-sheet.ios.tsx`). */
export function ChoiceSheet({
  open,
  title,
  options,
  value,
  query,
  onQuery,
  searchPlaceholder,
  emptyText,
  clearLabel,
  onChoose,
  onClose,
}: ChoiceSheetProps): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Sheet open={open} title={title} onClose={onClose}>
      <SearchField
        value={query}
        onChangeText={onQuery}
        placeholder={searchPlaceholder}
        accessibilityLabel={searchPlaceholder}
        autoCorrect={false}
      />
      {clearLabel ? (
        <ListRow title={clearLabel} onPress={() => onChoose(null)} />
      ) : null}
      {options.map((option) => (
        <ListRow
          key={option.value}
          title={option.label}
          subtitle={option.detail}
          status={
            option.value === value
              ? { label: "Selected", tone: "accent" }
              : undefined
          }
          onPress={option.disabled ? undefined : () => onChoose(option.value)}
          style={option.disabled ? { opacity: 0.5 } : undefined}
        />
      ))}
      {options.length === 0 ? (
        <NText
          variant="small"
          color={colors.textTertiary}
          style={{ paddingVertical: 16 }}
        >
          {emptyText}
        </NText>
      ) : null}
    </Sheet>
  );
}
