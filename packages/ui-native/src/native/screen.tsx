//! A native surface: SwiftUI on iOS (`screen.ios.tsx`), Jetpack Compose on
//! Android, themed with the app's accent.

import React from "react";
import { type StyleProp, type ViewStyle } from "react-native";
import { Host } from "@expo/ui";

import { useTheme } from "../theme";

export interface NativeHostProps {
  children: React.ReactNode;
  /** Size to the content instead of filling the parent. */
  fit?: boolean;
  style?: StyleProp<ViewStyle>;
}

export function NativeHost({
  children,
  fit = false,
  style,
}: NativeHostProps): React.JSX.Element {
  const { colors, resolved } = useTheme();
  return (
    <Host
      colorScheme={resolved}
      seedColor={colors.accentDefault}
      matchContents={fit ? { vertical: true } : false}
      style={[fit ? undefined : { flex: 1 }, style]}
    >
      {children}
    </Host>
  );
}
