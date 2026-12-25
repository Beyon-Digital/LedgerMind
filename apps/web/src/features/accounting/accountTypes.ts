import type { IconName } from "@finops/icons";

export const ACCOUNT_TYPES = [
  { value: "ASSET", label: "Asset", icon: "wallet" },
  { value: "LIABILITY", label: "Liability", icon: "payments" },
  { value: "EQUITY", label: "Equity", icon: "users" },
  { value: "REVENUE", label: "Revenue", icon: "money-in" },
  { value: "EXPENSE", label: "Expense", icon: "money-out" },
] as const satisfies ReadonlyArray<{ value: string; label: string; icon: IconName }>;
