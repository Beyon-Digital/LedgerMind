import React, { useState } from "react";
import { Platform, Pressable, StyleSheet, View } from "react-native";
import DateTimePicker from "@react-native-community/datetimepicker";
import { Button, NIcon, NText, useTheme } from "@finops/ui-native";
import { radius } from "@finops/design-tokens";

import { Sheet } from "./sheet";

function toIso(d: Date): string {
  const y = d.getFullYear();
  const m = `${d.getMonth() + 1}`.padStart(2, "0");
  const day = `${d.getDate()}`.padStart(2, "0");
  return `${y}-${m}-${day}`;
}

function parseIso(value: string): Date {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value.trim());
  if (!m) return new Date();
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  return isNaN(d.getTime()) ? new Date() : d;
}

/** Native date field — a field-style control that opens the platform date
 * picker (Material dialog on Android, wheel in a sheet on iOS) and emits
 * `YYYY-MM-DD`. `required=false` rows get a Clear affordance. */
export function DateField({
  value,
  placeholder = "Pick a date",
  onChange,
  disabled,
  required = true,
}: {
  value: string;
  placeholder?: string;
  onChange: (iso: string) => void;
  disabled?: boolean;
  required?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<Date>(() => parseIso(value));

  const commit = (d?: Date) => {
    if (!d) return;
    setDraft(d);
    onChange(toIso(d));
  };

  return (
    <>
      <Pressable
        accessibilityRole="button"
        disabled={disabled}
        onPress={() => {
          setDraft(parseIso(value));
          if (Platform.OS === "android") {
            setOpen(true);
          } else {
            setOpen(true);
          }
        }}
        style={[
          styles.field,
          {
            backgroundColor: colors.surfaceSecondary,
            opacity: disabled ? 0.5 : 1,
          },
        ]}
      >
        <NText
          variant="body"
          color={value ? colors.textPrimary : colors.textTertiary}
          style={{ flex: 1 }}
          numberOfLines={1}
        >
          {value || placeholder}
        </NText>
        <NIcon name="calendar" size={16} color={colors.textTertiary} />
      </Pressable>

      {Platform.OS === "android" && open ? (
        <DateTimePicker
          value={draft}
          mode="date"
          onChange={(event, selected) => {
            setOpen(false);
            if (event.type === "set") commit(selected);
          }}
        />
      ) : null}

      {Platform.OS === "ios" ? (
        <Sheet
          open={open}
          title={placeholder}
          onClose={() => setOpen(false)}
          footer={
            <View style={styles.iosFooter}>
              {!required ? (
                <Button
                  variant="ghost"
                  onPress={() => {
                    onChange("");
                    setOpen(false);
                  }}
                >
                  Clear
                </Button>
              ) : null}
              <Button
                variant="primary"
                onPress={() => {
                  commit(draft);
                  setOpen(false);
                }}
                style={{ flex: 1 }}
              >
                Done
              </Button>
            </View>
          }
        >
          <DateTimePicker
            value={draft}
            mode="date"
            display="spinner"
            onChange={(_event, selected) => {
              if (selected) setDraft(selected);
            }}
            style={styles.iosPicker}
          />
        </Sheet>
      ) : null}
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
  iosPicker: { alignSelf: "center", marginVertical: 8 },
  iosFooter: { flexDirection: "row", gap: 10, alignItems: "center" },
});
