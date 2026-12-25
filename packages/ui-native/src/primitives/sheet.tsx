import React, { useRef } from "react";
import {
  KeyboardAvoidingView,
  Modal,
  Platform,
  Pressable,
  ScrollView,
  StyleSheet,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { radius } from "@finops/design-tokens";

import { NText } from "../atoms";
import { useTheme } from "../theme";

/** A tablet shows a sheet as a panel of this width, not edge to edge. */
const PANEL = 560;

export interface SheetProps {
  open: boolean;
  title: string;
  subtitle?: string;
  onClose: () => void;
  children: React.ReactNode;
  footer?: React.ReactNode;
}

/** A bottom sheet: a title, content that scrolls, and an optional footer. It
 * mounts when first opened and stays, so it can slide away; a form full of
 * pickers costs nothing until one is used. */
export function Sheet(props: SheetProps): React.JSX.Element | null {
  const used = useRef(false);
  if (props.open) used.current = true;
  return used.current ? <SheetPanel {...props} /> : null;
}

function SheetPanel({
  open,
  title,
  subtitle,
  onClose,
  children,
  footer,
}: SheetProps): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  return (
    <Modal
      visible={open}
      animationType="slide"
      transparent
      onRequestClose={onClose}
    >
      <KeyboardAvoidingView
        style={styles.kav}
        behavior={Platform.OS === "ios" ? "padding" : undefined}
      >
        <Pressable
          accessibilityLabel="Close"
          accessibilityRole="button"
          style={styles.scrim}
          onPress={onClose}
        />
        <View
          style={[
            styles.sheet,
            {
              backgroundColor: colors.surfacePrimary,
              paddingBottom: 18 + insets.bottom,
            },
          ]}
        >
          <View
            style={[styles.grabber, { backgroundColor: colors.borderStrong }]}
          />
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
              style={{ marginTop: 4 }}
            >
              {subtitle}
            </NText>
          ) : null}
          <ScrollView style={styles.body} keyboardShouldPersistTaps="handled">
            {children}
          </ScrollView>
          {footer ? <View style={styles.footer}>{footer}</View> : null}
        </View>
      </KeyboardAvoidingView>
    </Modal>
  );
}

const styles = StyleSheet.create({
  kav: { flex: 1, justifyContent: "flex-end" },
  scrim: {
    position: "absolute",
    top: 0,
    left: 0,
    right: 0,
    bottom: 0,
    backgroundColor: "rgba(0,0,0,0.4)",
  },
  sheet: {
    borderTopLeftRadius: radius.xl,
    borderTopRightRadius: radius.xl,
    paddingHorizontal: 18,
    paddingTop: 10,
    maxHeight: "88%",
    width: "100%",
    maxWidth: PANEL,
    alignSelf: "center",
  },
  grabber: {
    width: 36,
    height: 4,
    borderRadius: 2,
    alignSelf: "center",
    marginBottom: 12,
  },
  body: { marginTop: 12, flexGrow: 0 },
  footer: {
    flexDirection: "row",
    justifyContent: "flex-end",
    gap: 10,
    marginTop: 14,
  },
});
