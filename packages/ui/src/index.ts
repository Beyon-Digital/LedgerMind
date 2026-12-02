/**
 * @finops/ui — canonical LedgerMind web design system (Figma
 * DP0CH4zvzzH3VJvG1DorFI). Styling resolves through the --lm-* custom
 * properties from @finops/design-tokens/styles.css plus ./styles.css —
 * import both once in the app entry.
 *
 * `DataTable` + `cn` are retained for the legacy app/ fixtures.
 */

// atoms
export { Icon, type IconProps } from "./components/icon";
export {
  Button,
  IconButton,
  type ButtonProps,
  type IconButtonProps,
  type ButtonVariant,
  type ButtonSize,
} from "./components/button";
export {
  TextField,
  SearchField,
  Select,
  type TextFieldProps,
  type SearchFieldProps,
  type SelectProps,
  type ControlSize,
} from "./components/input";
export { Checkbox, Switch, type CheckboxProps, type SwitchProps } from "./components/checkbox";
export {
  Badge,
  Avatar,
  type BadgeProps,
  type BadgeTone,
  type AvatarProps,
  type AvatarTone,
  type AvatarSize,
} from "./components/badge";
export {
  TabItem,
  SegmentedControl,
  Segmented,
  type TabItemProps,
  type SegmentedControlProps,
} from "./components/tabs";
export {
  Divider,
  Skeleton,
  Spinner,
  type DividerProps,
  type SkeletonProps,
  type SpinnerProps,
} from "./components/feedback";
export {
  Surface,
  Text,
  MoneyText,
  type SurfaceProps,
  type SurfaceTone,
  type TextProps,
  type TextVariant,
  type TextColor,
  type MoneyTextProps,
} from "./components/surface";

// molecules
export {
  NavItem,
  WorkspaceSwitcher,
  type NavItemProps,
  type NavItemLayout,
  type WorkspaceSwitcherProps,
} from "./components/nav-item";
export { MetricCard, KPIGrid, type MetricCardProps } from "./components/metric-card";
export {
  FormField,
  FilterBar,
  type FormFieldProps,
  type FilterBarProps,
} from "./components/form-field";
export {
  TransactionRow,
  RecordRow,
  TaskRow,
  MoneyRow,
  EvidenceRow,
  ActivityItem,
  PromptChip,
  EmptyState,
  ErrorState,
  PermissionState,
  RowSkeleton,
  type TransactionRowProps,
  type RecordRowProps,
  type TaskRowProps,
  type MoneyRowProps,
  type EvidenceRowProps,
  type ActivityItemProps,
  type PromptChipProps,
  type EmptyStateProps,
  type ErrorStateProps,
} from "./components/rows";
export {
  Notice,
  Kv,
  Step,
  Choice,
  type NoticeProps,
  type NoticeTone,
  type KvProps,
  type StepProps,
  type StepState,
  type ChoiceProps,
} from "./components/blocks";

// organisms
export {
  AppSidebar,
  LogoMark,
  type AppSidebarProps,
  type NavGroupSpec,
} from "./organisms/app-sidebar";
export { TopBar, type TopBarProps } from "./organisms/top-bar";
export { PageHeader, type PageHeaderProps } from "./organisms/page-header";
export { PageHeaderSlotContext, type PageHeaderSlot } from "./organisms/page-header-slot";
export {
  CardShell,
  CashFlowCard,
  RecentActivityCard,
  type CardShellProps,
  type CashFlowCardProps,
  type RecentActivityCardProps,
  type RecentActivityItem,
} from "./organisms/cards";
export { DataCard, type DataCardProps, type DataCardFilter } from "./organisms/data-card";
export { Modal, type ModalProps } from "./organisms/modal";
export {
  ReconciliationWorkbench,
  type ReconciliationWorkbenchProps,
  type WorkbenchTransaction,
  type WorkbenchSuggestion,
} from "./organisms/reconciliation";
export {
  FinancialReport,
  type FinancialReportProps,
  type ReportRowData,
  type ReportSectionData,
} from "./organisms/report";
export {
  CopilotToolCard,
  CopilotApprovalCard,
  CopilotComposer,
  CopilotWorkspace,
  CopilotMessage,
  type CopilotToolCardProps,
  type CopilotApprovalCardProps,
  type CopilotComposerProps,
  type CopilotWorkspaceProps,
  type CopilotMessageProps,
} from "./organisms/copilot";

// retained for the legacy app/ fixtures (contract tests)
export { DataTable, type DataTableProps } from "./components/data-table";
export { cn } from "./lib/utils";

export { Illustration, type IllustrationProps } from "./components/illustration";
export type { IllustrationName } from "@finops/icons";
