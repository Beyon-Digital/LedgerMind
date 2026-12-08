import React from "react";
import { Host } from "@expo/ui/swift-ui";
import { tint } from "@expo/ui/swift-ui/modifiers";

import { useTheme } from "../theme";
import type { NativeHostProps } from "./screen";

export type { NativeHostProps } from "./screen";

export function NativeHost({
  children,
  fit = false,
  style,
}: NativeHostProps): React.JSX.Element {
  const { colors, resolved } = useTheme();
  return (
    <Host
      colorScheme={resolved}
      modifiers={[tint(colors.accentDefault)]}
      matchContents={fit ? { vertical: true } : false}
      style={[fit ? undefined : { flex: 1 }, style]}
    >
      {children}
    </Host>
  );
}
