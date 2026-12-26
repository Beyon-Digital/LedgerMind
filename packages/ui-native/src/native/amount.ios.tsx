import React from "react";
import { Text } from "@expo/ui";
import { fixedSize, monospacedDigit } from "@expo/ui/swift-ui/modifiers";

import type { NativeAmountProps } from "./amount";

export type { NativeAmountProps } from "./amount";

export function NativeAmount({
  children,
  color,
}: NativeAmountProps): React.JSX.Element {
  return (
    <Text
      numberOfLines={1}
      // Its whole width first: a long name wraps, an amount is never cut.
      modifiers={[
        monospacedDigit(),
        fixedSize({ horizontal: true, vertical: false }),
      ]}
      textStyle={{ color, fontWeight: "500" }}
    >
      {children}
    </Text>
  );
}
