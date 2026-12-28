import React from "react";
import {
  ScrollView,
  StyleSheet,
  View,
  useWindowDimensions,
} from "react-native";
import { RNHostView } from "@expo/ui/swift-ui";

import { NText } from "../atoms";
import { useTheme } from "../theme";
import type { SheetProps } from "./sheet";
import { SystemSheet } from "./system-sheet.ios";

export type { SheetProps } from "./sheet";

/** A sheet is never taller than this part of the screen; the rest scrolls. */
const TALLEST = 0.86;

/** The system's sheet around the app's own content: a title, content that
 * scrolls when it is long, and an optional footer. */
export function Sheet({
  open,
  title,
  subtitle,
  onClose,
  children,
  footer,
}: SheetProps): React.JSX.Element {
  const { colors } = useTheme();
  const { height } = useWindowDimensions();
  return (
    <SystemSheet
      open={open}
      onClose={onClose}
      fit
      background={colors.surfacePrimary}
    >
      <RNHostView matchContents={{ vertical: true }}>
        <View
          accessibilityViewIsModal
          onAccessibilityEscape={onClose}
          style={[styles.sheet, { maxHeight: height * TALLEST }]}
        >
          <NText
            variant="heading"
            color={colors.textPrimary}
            accessibilityRole="header"
          >
            {title}
          </NText>
          {subtitle ? (
            <NText
              variant="small"
              color={colors.textSecondary}
              style={styles.subtitle}
            >
              {subtitle}
            </NText>
          ) : null}
          <ScrollView
            style={styles.body}
            keyboardShouldPersistTaps="handled"
            alwaysBounceVertical={false}
          >
            {children}
          </ScrollView>
          {footer ? <View style={styles.footer}>{footer}</View> : null}
        </View>
      </RNHostView>
    </SystemSheet>
  );
}

const styles = StyleSheet.create({
  sheet: { paddingHorizontal: 20, paddingTop: 28, paddingBottom: 12 },
  subtitle: { marginTop: 4 },
  body: { marginTop: 14, flexGrow: 0, flexShrink: 1 },
  footer: {
    flexDirection: "row",
    justifyContent: "flex-end",
    gap: 10,
    marginTop: 14,
  },
});
