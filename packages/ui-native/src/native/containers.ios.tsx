import React from "react";
import { FieldGroup } from "@expo/ui";
import { List } from "@expo/ui/swift-ui";
import {
  refreshable,
  scrollContentBackground,
} from "@expo/ui/swift-ui/modifiers";

import type { NativeListProps } from "./containers";

export type { NativeListProps } from "./containers";

// The system's grouped backdrop is hidden so the app's warm neutral shows.
const backdrop = scrollContentBackground("hidden");

export function NativeList({
  children,
  onRefresh,
}: NativeListProps): React.JSX.Element {
  return (
    <List
      modifiers={onRefresh ? [backdrop, refreshable(onRefresh)] : [backdrop]}
    >
      {children}
    </List>
  );
}

export function NativeForm({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  return <FieldGroup modifiers={[backdrop]}>{children}</FieldGroup>;
}
