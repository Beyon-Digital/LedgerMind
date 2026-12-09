import React from "react";
import { Text } from "@expo/ui";
import { monospacedDigit } from "@expo/ui/swift-ui/modifiers";

import type { NativeAmountProps } from "./amount";

export type { NativeAmountProps } from "./amount";

export function NativeAmount({
  children,
  color,
}: NativeAmountProps): React.JSX.Element {
  return (
    <Text
      numberOfLines={1}
      modifiers={[monospacedDigit()]}
      textStyle={{ color, fontWeight: "500" }}
    >
      {children}
    </Text>
  );
}
