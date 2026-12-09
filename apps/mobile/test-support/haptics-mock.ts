//! expo-haptics in jest: every call is recorded and does nothing.

export const notificationAsync = jest.fn(async () => undefined);
export const impactAsync = jest.fn(async () => undefined);
export const selectionAsync = jest.fn(async () => undefined);

export const NotificationFeedbackType = {
  Success: "success",
  Warning: "warning",
  Error: "error",
} as const;

export const ImpactFeedbackStyle = {
  Light: "light",
  Medium: "medium",
  Heavy: "heavy",
} as const;
