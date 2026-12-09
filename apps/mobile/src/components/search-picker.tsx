//! A field that opens a searchable sheet: for lists too long to scroll, like the
//! chart of accounts or the contacts.

import React, { useState } from "react";
import { Pressable, StyleSheet } from "react-native";
import { radius } from "@finops/design-tokens";
import {
  ListRow,
  NIcon,
  NText,
  SearchField,
  useTheme,
} from "@finops/ui-native";

import { Sheet } from "./sheet";

export interface SearchOption {
  value: string;
  label: string;
  subtitle?: string;
}

const SHOWN = 60;

export function SearchPicker({
  label,
  value,
  placeholder,
  options,
  onChange,
  clearLabel,
}: {
  /** What the field is for; also the sheet's title. */
  label: string;
  value: string;
  placeholder: string;
  options: SearchOption[];
  onChange: (value: string) => void;
  /** For an optional field: the choice that empties it. */
  clearLabel?: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const selected = options.find((o) => o.value === value);
  const needle = search.trim().toLowerCase();
  const shown = options
    .filter((o) =>
      `${o.label} ${o.subtitle ?? ""}`.toLowerCase().includes(needle),
    )
    .slice(0, SHOWN);
  const choose = (next: string) => {
    setOpen(false);
    setSearch("");
    onChange(next);
  };
  return (
    <>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={`${label}: ${selected?.label ?? placeholder}`}
        onPress={() => setOpen(true)}
        style={[styles.field, { backgroundColor: colors.surfaceSecondary }]}
      >
        <NText
          variant="body"
          color={selected ? colors.textPrimary : colors.textTertiary}
          style={{ flex: 1 }}
          numberOfLines={1}
        >
          {selected?.label ?? placeholder}
        </NText>
        <NIcon name="chevron-down" size={16} color={colors.textTertiary} />
      </Pressable>
      <Sheet open={open} title={label} onClose={() => setOpen(false)}>
        <SearchField
          value={search}
          onChangeText={setSearch}
          placeholder="Search"
        />
        {clearLabel && value ? (
          <ListRow title={clearLabel} onPress={() => choose("")} />
        ) : null}
        {shown.map((o) => (
          <ListRow
            key={o.value}
            title={o.label}
            subtitle={o.subtitle}
            status={
              o.value === value
                ? { label: "Selected", tone: "accent" }
                : undefined
            }
            onPress={() => choose(o.value)}
          />
        ))}
        {shown.length === 0 ? (
          <NText
            variant="small"
            color={colors.textTertiary}
            style={{ paddingVertical: 16 }}
          >
            Nothing matches.
          </NText>
        ) : null}
      </Sheet>
    </>
  );
}

const styles = StyleSheet.create({
  field: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    borderRadius: radius.control,
    paddingHorizontal: 16,
    height: 44,
  },
});
