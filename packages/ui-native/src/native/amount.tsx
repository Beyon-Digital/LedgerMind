//! A money figure inside a native list: the exact string as given, in digits
//! that line up (Android's default digits already do), never animated.

import React from "react";
import { Text } from "@expo/ui";

export interface NativeAmountProps {
  /** Already formatted (`formatMoney`); shown as written. */
  children: string;
  color?: string;
}

export function NativeAmount({
  children,
  color,
}: NativeAmountProps): React.JSX.Element {
  return (
    <Text numberOfLines={1} textStyle={{ color, fontWeight: "500" }}>
      {children}
    </Text>
  );
}
