//! The app's icons, named by the shared icon names. They are LedgerMind's own
//! drawings on both platforms (ADR-0017), not the platform's symbols.

import React from "react";
import type { ColorValue } from "react-native";
import type { IconName } from "@finops/icons";

import { LedgerIcon } from "../ledger-icon";

export function Symbol({
  name,
  size = 22,
  color,
}: {
  name: IconName;
  size?: number;
  color?: ColorValue;
}): React.JSX.Element {
  return <LedgerIcon name={name} size={size} color={color} />;
}
