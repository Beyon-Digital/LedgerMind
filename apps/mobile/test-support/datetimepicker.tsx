//! A stand-in for the platform's date picker: a plain view that keeps the props
//! it was given, so a test can read its bounds and fire its `onChange`.

import React from "react";
import { View } from "react-native";

export default function DateTimePicker(
  props: Record<string, unknown>,
): React.JSX.Element {
  return <View testID="date-time-picker" {...props} />;
}
