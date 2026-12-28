import React, { useEffect } from "react";
import {
  Button,
  HStack,
  Image,
  List,
  NavigationStack,
  Spacer,
  Text,
  Toolbar,
  ToolbarItem,
  VStack,
  useNativeState,
} from "@expo/ui/swift-ui";
import {
  accessibilityAddTraits,
  contentShape,
  disabled,
  font,
  foregroundStyle,
  listRowBackground,
  navigationBarTitleDisplayMode,
  navigationTitle,
  scrollContentBackground,
  searchable,
  shapes,
} from "@expo/ui/swift-ui/modifiers";

import { useTheme } from "../theme";
import type { ChoiceSheetProps } from "./choice-sheet";
import { SystemSheet } from "./system-sheet.ios";

export type { ChoiceSheetProps } from "./choice-sheet";

/** The list a `Combobox` opens on iOS: the system's sheet, bar, search field
 * and list, with the app's accent and warm neutrals. */
export function ChoiceSheet({
  open,
  title,
  options,
  value,
  onQuery,
  searchPlaceholder,
  emptyText,
  clearLabel,
  onChoose,
  onClose,
}: ChoiceSheetProps): React.JSX.Element {
  const { colors } = useTheme();
  const typed = useNativeState("");
  // Opened again, it starts with the whole list.
  useEffect(() => {
    if (!open) typed.value = "";
  }, [open, typed]);

  const row = listRowBackground(colors.surfacePrimary);
  const primary = foregroundStyle(colors.textPrimary);
  const secondary = foregroundStyle(colors.textSecondary);
  return (
    <SystemSheet open={open} onClose={onClose} background={colors.bgBase}>
      <NavigationStack>
        <Toolbar>
          <List
            modifiers={[
              scrollContentBackground("hidden"),
              navigationTitle(title),
              navigationBarTitleDisplayMode("inline"),
              searchable(typed, {
                prompt: searchPlaceholder,
                placement: "navigationBarDrawer",
                onChange: onQuery,
              }),
            ]}
          >
            {clearLabel ? (
              <Button
                label={clearLabel}
                onPress={() => onChoose(null)}
                modifiers={[row]}
              />
            ) : null}
            {options.map((option) => {
              const selected = option.value === value;
              return (
                <Button
                  key={option.value}
                  onPress={
                    option.disabled ? undefined : () => onChoose(option.value)
                  }
                  modifiers={[
                    row,
                    ...(option.disabled ? [disabled()] : []),
                    ...(selected
                      ? [accessibilityAddTraits(["isSelected"])]
                      : []),
                  ]}
                >
                  <HStack modifiers={[contentShape(shapes.rectangle())]}>
                    <VStack alignment="leading" spacing={2}>
                      <Text modifiers={[primary]}>{option.label}</Text>
                      {option.detail ? (
                        <Text
                          modifiers={[
                            secondary,
                            font({ textStyle: "subheadline" }),
                          ]}
                        >
                          {option.detail}
                        </Text>
                      ) : null}
                    </VStack>
                    <Spacer />
                    {selected ? (
                      <Image
                        systemName="checkmark"
                        color={colors.accentDefault}
                        modifiers={[
                          font({ textStyle: "body", weight: "semibold" }),
                        ]}
                      />
                    ) : null}
                  </HStack>
                </Button>
              );
            })}
            {options.length === 0 ? (
              <Text modifiers={[row, secondary]}>{emptyText}</Text>
            ) : null}
          </List>
          <Toolbar.Content>
            <ToolbarItem placement="cancellationAction">
              <Button role="close" label="Close" onPress={onClose} />
            </ToolbarItem>
          </Toolbar.Content>
        </Toolbar>
      </NavigationStack>
    </SystemSheet>
  );
}
