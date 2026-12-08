//! The scrolling containers. `NativeList` holds record rows (pull to refresh);
//! `NativeForm` holds grouped sections, as settings and detail screens do. On
//! iOS (`containers.ios.tsx`) the app's own background shows through.

import React from "react";
import { FieldGroup, List } from "@expo/ui";

export interface NativeListProps {
  children: React.ReactNode;
  onRefresh?: () => Promise<void>;
}

export function NativeList({
  children,
  onRefresh,
}: NativeListProps): React.JSX.Element {
  return <List onRefresh={onRefresh}>{children}</List>;
}

export function NativeForm({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  return <FieldGroup>{children}</FieldGroup>;
}
