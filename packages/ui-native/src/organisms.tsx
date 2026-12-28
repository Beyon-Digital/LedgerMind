import React from "react";
import {
  ActivityIndicator,
  Pressable,
  ScrollView,
  StyleSheet,
  TextInput,
  View,
  type StyleProp,
  type TextStyle,
  type ViewStyle,
} from "react-native";
import type { IconName } from "@finops/icons";
import { motion, radius } from "@finops/design-tokens";
import { formatMoney, scaledMoney } from "@finops/api-client";
import type { ReadableView, RuleWords } from "@finops/api-client";
import Animated, {
  FadeIn,
  FadeOut,
  LinearTransition,
} from "react-native-reanimated";

import {
  Badge,
  Button,
  Card,
  IconButton,
  NIcon,
  NText,
  SearchField,
  Skeleton,
  Spinner,
} from "./atoms";
import { EmptyState, ErrorState, IconChip, RowSkeleton } from "./molecules";
import { PressableScale, useReducedMotion } from "./motion";
import { SuccessMark } from "./success-mark";
import { Symbol } from "./native/symbol";
import { useTheme } from "./theme";
import { slopFor, useLargeText } from "./access";

export function PageHeader({
  title,
  subtitle,
  actions,
}: {
  title: string;
  subtitle?: string;
  actions?: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={{ marginBottom: 16 }}>
      <View style={{ flexDirection: "row", alignItems: "flex-start", gap: 10 }}>
        <View style={{ flex: 1, minWidth: 0 }}>
          <NText
            accessibilityRole="header"
            variant="title"
            color={colors.textPrimary}
          >
            {title}
          </NText>
          {subtitle ? (
            <NText
              variant="small"
              color={colors.textSecondary}
              style={{ marginTop: 3 }}
            >
              {subtitle}
            </NText>
          ) : null}
        </View>
        {actions ? (
          <View style={{ flexDirection: "row", gap: 8 }}>{actions}</View>
        ) : null}
      </View>
    </View>
  );
}

export function CardShell({
  title,
  subtitle,
  aside,
  icon,
  children,
  style,
  onPress,
  pressLabel,
}: {
  /** Opens what the card sums up: the heading becomes the button. */
  onPress?: () => void;
  /** Its spoken name, e.g. "View invoices". */
  pressLabel?: string;
  /** The section's picture, beside its title. */
  icon?: IconName;
  title?: string;
  subtitle?: string;
  aside?: React.ReactNode;
  children: React.ReactNode;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const heading = (
    <View
      style={{
        flexDirection: "row",
        alignItems: icon && !subtitle ? "center" : "flex-start",
        gap: icon ? 12 : 0,
      }}
    >
      {icon ? <IconChip icon={icon} size="sm" /> : null}
      <View style={{ flex: 1, minWidth: 0 }}>
        {title ? (
          <NText
            // A heading to jump between; one that opens something is a button.
            accessibilityRole={onPress ? undefined : "header"}
            variant="headingSm"
            color={colors.textPrimary}
          >
            {title}
          </NText>
        ) : null}
        {subtitle ? (
          <NText
            variant="caption"
            color={colors.textTertiary}
            style={{ marginTop: 2 }}
          >
            {subtitle}
          </NText>
        ) : null}
      </View>
      {aside}
      {onPress ? (
        <Symbol name="chevron" size={18} color={colors.textTertiary} />
      ) : null}
    </View>
  );
  return (
    <Card style={style}>
      {title || aside ? (
        onPress ? (
          <PressableScale
            accessibilityRole="button"
            accessibilityLabel={pressLabel ?? title}
            onPress={onPress}
            style={{ marginBottom: 10, minHeight: 44 }}
          >
            {heading}
          </PressableScale>
        ) : (
          <View style={{ marginBottom: 10 }}>{heading}</View>
        )
      ) : null}
      {children}
    </Card>
  );
}

export interface DataCardFilter {
  search?: string;
  onSearchChange?: (value: string) => void;
  searchPlaceholder?: string;
}

export function DataCard({
  title,
  subtitle,
  aside,
  filter,
  loading = false,
  error = null,
  onRetry,
  empty,
  footer,
  icon,
  children,
  style,
}: {
  /** The section's picture; its empty state shows it too. */
  icon?: IconName;
  title?: string;
  subtitle?: string;
  aside?: React.ReactNode;
  filter?: DataCardFilter;
  loading?: boolean;
  error?: { message: string } | null;
  onRetry?: () => void;
  empty?: {
    title: string;
    body?: string;
    icon?: IconName;
    action?: React.ReactNode;
  } | null;
  footer?: React.ReactNode;
  children: React.ReactNode;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const count = React.Children.count(children);
  let body: React.ReactNode = children;
  if (loading) {
    body = (
      <View>
        <RowSkeleton />
        <RowSkeleton />
        <RowSkeleton />
      </View>
    );
  } else if (error) {
    body = (
      <ErrorState
        title="Something went wrong"
        body={error.message}
        onRetry={onRetry}
      />
    );
  } else if (count === 0) {
    body = (
      <EmptyState
        icon={empty?.icon ?? icon}
        title={empty?.title ?? "Nothing here yet"}
        body={empty?.body}
        action={empty?.action}
      />
    );
  }
  return (
    <CardShell
      title={title}
      subtitle={subtitle}
      aside={aside}
      icon={icon}
      style={style}
    >
      {filter ? (
        <View style={{ marginBottom: 8 }}>
          <SearchField
            accessibilityLabel={filter.searchPlaceholder ?? "Search"}
            value={filter.search}
            onChangeText={filter.onSearchChange}
            placeholder={filter.searchPlaceholder ?? "Search"}
          />
        </View>
      ) : null}
      {body}
      {footer ? <View style={{ marginTop: 10 }}>{footer}</View> : null}
    </CardShell>
  );
}

export interface CashFlowRow {
  key: string;
  /** The month in words, as shown. */
  month: string;
  /** Exact amounts, which only size the bars. */
  inflow: string;
  outflow: string;
  /** The amounts as shown and as read aloud. */
  inflowText: string;
  outflowText: string;
}

/** Share of the longest bar in thousandths, by bigint division: money is never
 * a binary float. Only a bar's length comes from it. */
function barShare(value: string, longest: bigint): number {
  const scaled = scaledMoney(value);
  if (longest <= 0n || scaled <= 0n) return 0;
  return Number((scaled * 1000n) / longest);
}

/** Cash in and cash out by month as two bars each. Direction is carried by the
 * words and by solid against outlined bars, never by colour alone; each month is
 * one spoken line with both values. Static: money never animates. */
export function CashFlowCard({
  title = "Cash in and out",
  subtitle,
  rows,
}: {
  title?: string;
  subtitle?: string;
  rows: CashFlowRow[];
}): React.JSX.Element {
  const { colors } = useTheme();
  const longest = rows.reduce((max, row) => {
    for (const value of [row.inflow, row.outflow]) {
      const scaled = scaledMoney(value);
      if (scaled > max) max = scaled;
    }
    return max;
  }, 0n);
  const solid = { backgroundColor: colors.accentDefault };
  const outlined = { borderWidth: 1.5, borderColor: colors.textSecondary };
  const bar = (value: string, look: ViewStyle) => (
    <View style={styles.flowTrack}>
      <View
        style={[
          styles.flowBar,
          look,
          { width: `${barShare(value, longest) / 10}%` },
        ]}
      />
    </View>
  );
  return (
    <CardShell title={title} subtitle={subtitle} icon="chart">
      <View style={styles.flowLegend}>
        {(
          [
            ["Cash in", solid],
            ["Cash out", outlined],
          ] as const
        ).map(([label, look]) => (
          <View key={label} style={styles.flowKey}>
            <View style={[styles.flowSwatch, look]} />
            <NText variant="small" color={colors.textSecondary}>
              {label}
            </NText>
          </View>
        ))}
      </View>
      {rows.map((row) => (
        <View
          key={row.key}
          accessible
          accessibilityLabel={`${row.month}: cash in ${row.inflowText}, cash out ${row.outflowText}`}
          style={styles.flowMonth}
        >
          <NText variant="label" color={colors.textPrimary}>
            {row.month}
          </NText>
          {(
            [
              ["In", row.inflow, row.inflowText, solid],
              ["Out", row.outflow, row.outflowText, outlined],
            ] as const
          ).map(([way, value, text, look]) => (
            <View key={way} style={styles.flowLine}>
              {bar(value, look)}
              <NText
                variant="caption"
                color={colors.textSecondary}
                style={styles.flowValue}
              >
                {`${way} ${text}`}
              </NText>
            </View>
          ))}
        </View>
      ))}
    </CardShell>
  );
}

export interface ReportRow {
  accountNumber: string;
  accountName: string;
  amounts: string[];
}

/** One line of a report, spoken whole: its name, then each figure with its
 * column. Large text puts the figures under the name. */
function ReportLine({
  name,
  columns,
  amounts,
  currency,
  strong = false,
  style,
}: {
  name: string;
  columns: string[];
  amounts: string[];
  currency: string | null;
  strong?: boolean;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const large = useLargeText();
  const figures = amounts.map((amount) => formatMoney(amount, currency));
  const figure = (text: string, place: StyleProp<TextStyle>) => (
    <NText
      variant="smallMedium"
      color={colors.textPrimary}
      style={place}
      numberOfLines={1}
      adjustsFontSizeToFit
      minimumFontScale={0.5}
    >
      {text}
    </NText>
  );
  return (
    <View
      accessible
      accessibilityLabel={[
        name,
        ...figures.map((text, i) =>
          columns.length > 1 && columns[i] ? `${columns[i]} ${text}` : text,
        ),
      ].join(", ")}
      style={[styles.reportRow, large && styles.reportStacked, style]}
    >
      <NText
        variant={strong ? "smallMedium" : "small"}
        color={colors.textPrimary}
        style={large ? undefined : { flex: 1, minWidth: 0 }}
        numberOfLines={strong ? undefined : 1}
      >
        {name}
      </NText>
      {figures.map((text, i) =>
        large ? (
          <View key={i} style={styles.reportUnder}>
            {columns.length > 1 ? (
              <NText variant="small" color={colors.textSecondary}>
                {columns[i]}
              </NText>
            ) : null}
            {figure(text, { flexShrink: 1 })}
          </View>
        ) : (
          <React.Fragment key={i}>
            {figure(text, styles.reportFigure)}
          </React.Fragment>
        ),
      )}
    </View>
  );
}

export function FinancialReport({
  title,
  subtitle,
  columns,
  sections,
  totals,
  totalsName = "Total",
  basis,
  loading = false,
  currency = null,
  icon,
}: {
  icon?: IconName;
  title: string;
  subtitle?: string;
  columns: string[];
  sections: Array<{
    name: string;
    rows: ReportRow[];
    total?: string[];
    /** What the section's total is, when it has a name of its own. */
    totalName?: string;
  }>;
  totals?: string[];
  /** What the last line is, such as "Net income". */
  totalsName?: string;
  /** What the figures go by, under them: dates and currency. */
  basis?: string;
  loading?: boolean;
  /** The books' currency, for every amount in the report. */
  currency?: string | null;
}): React.JSX.Element {
  const { colors } = useTheme();
  const large = useLargeText();
  return (
    <CardShell title={title} subtitle={subtitle} icon={icon}>
      {loading ? (
        <View
          accessible
          accessibilityRole="progressbar"
          accessibilityLabel={`Loading ${title}`}
          style={{ gap: 14, paddingVertical: 6 }}
        >
          {(["70%", "55%", "64%", "48%", "60%"] as const).map((width) => (
            <Skeleton key={width} height={12} width={width} />
          ))}
        </View>
      ) : (
        <View>
          {large ? null : (
            <View style={styles.reportHead}>
              <NText
                variant="caption"
                color={colors.textTertiary}
                style={{ flex: 1 }}
              >
                Account
              </NText>
              {columns.map((c, i) => (
                <NText
                  key={i}
                  variant="caption"
                  color={colors.textTertiary}
                  style={styles.reportFigure}
                  numberOfLines={1}
                >
                  {c}
                </NText>
              ))}
            </View>
          )}
          {sections.map((section) => (
            <View key={section.name}>
              <NText
                accessibilityRole="header"
                variant="smallMedium"
                color={colors.textSecondary}
                style={{ marginTop: 10, marginBottom: 2 }}
              >
                {section.name}
              </NText>
              {section.rows.map((row) => (
                <ReportLine
                  key={`${row.accountNumber} ${row.accountName}`}
                  name={[row.accountNumber, row.accountName]
                    .filter(Boolean)
                    .join(" · ")}
                  columns={columns}
                  amounts={row.amounts}
                  currency={currency}
                />
              ))}
              {section.total ? (
                <ReportLine
                  name={section.totalName ?? "Total"}
                  columns={columns}
                  amounts={section.total}
                  currency={currency}
                  strong
                  style={{
                    borderTopWidth: 1,
                    borderTopColor: colors.borderDefault,
                  }}
                />
              ) : null}
            </View>
          ))}
          {totals && totals.length > 0 ? (
            <ReportLine
              name={totalsName}
              columns={columns}
              amounts={totals}
              currency={currency}
              strong
              style={{
                borderTopWidth: 1,
                borderTopColor: colors.borderStrong,
                marginTop: 8,
              }}
            />
          ) : null}
          {basis ? (
            <NText
              variant="caption"
              color={colors.textTertiary}
              style={{ marginTop: 8 }}
            >
              {basis}
            </NText>
          ) : null}
        </View>
      )}
    </CardShell>
  );
}

// ---------- Copilot ----------

export function CopilotMessage({
  role,
  children,
}: {
  role: "user" | "assistant";
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  const user = role === "user";
  return (
    <View style={{ alignItems: "flex-start", paddingVertical: 4 }}>
      <View
        style={[
          styles.bubble,
          user
            ? { backgroundColor: colors.accentSubtle }
            : { backgroundColor: "transparent" },
        ]}
      >
        {typeof children === "string" ? (
          <NText variant="body" color={colors.textPrimary}>
            {children}
          </NText>
        ) : (
          // Structured content (e.g. markdown-rendered assistant prose)
          // brings its own NText/Views — Views inside a Text are unreliable
          // on Android, so they can't nest under the string wrapper.
          children
        )}
      </View>
    </View>
  );
}

/** The leading mark of a tool row: a small spinner while it runs, a drawn check
 * once it is done. With reduced motion the spinner is a still clock. */
function ToolStateMark({ done }: { done: boolean }): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  return (
    <View style={styles.toolMark}>
      {done ? (
        <SuccessMark size={18} ring={false} />
      ) : reduced ? (
        <NIcon name="clock" size={15} color={colors.textSecondary} />
      ) : (
        <ActivityIndicator size="small" color={colors.textSecondary} />
      )}
    </View>
  );
}

export function CopilotToolCard({
  name,
  status,
  meta,
}: {
  name: string;
  status: { label: string; tone: "success" | "info" | "neutral" };
  meta?: string;
  /** Kept for callers that pass one; the mark now follows the status. */
  icon?: IconName;
}): React.JSX.Element {
  const { colors } = useTheme();
  const done = status.tone === "success";
  return (
    <View
      style={[styles.toolCard, { backgroundColor: colors.surfaceSecondary }]}
    >
      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        <ToolStateMark done={done} />
        <NText
          variant="smallMedium"
          color={colors.textPrimary}
          style={{ flex: 1 }}
          numberOfLines={1}
        >
          {name}
        </NText>
        <Badge tone={status.tone}>{status.label}</Badge>
      </View>
      {meta ? (
        <NText
          variant="caption"
          color={colors.textTertiary}
          style={{ marginTop: 5 }}
        >
          {meta}
        </NText>
      ) : null}
    </View>
  );
}

export type ApprovalDecision = "approved" | "rejected";

export function CopilotApprovalCard({
  title,
  detail,
  approving,
  rejecting,
  decided,
  onApprove,
  onReject,
}: {
  title: string;
  detail?: string;
  approving?: boolean;
  rejecting?: boolean;
  /** The decision was recorded: the clock becomes a check or a cross, the
   * border settles to neutral, and the actions give way to one outcome line.
   * Rejecting is a calm change of state, never a bounce. */
  decided?: ApprovalDecision;
  onApprove?: () => void;
  onReject?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const approved = decided === "approved";
  const collapse = LinearTransition.springify()
    .stiffness(motion.spring.snappy.stiffness)
    .damping(motion.spring.snappy.damping);
  return (
    <Animated.View
      layout={reduced ? undefined : collapse}
      style={[
        styles.approval,
        decided
          ? {
              backgroundColor: colors.surfaceSecondary,
              borderColor: approved
                ? colors.positiveDefault
                : colors.borderStrong,
            }
          : {
              backgroundColor: colors.warningSubtle,
              borderColor: colors.warningDefault,
            },
      ]}
    >
      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        {decided ? (
          approved ? (
            <SuccessMark size={20} ring={false} />
          ) : (
            <NIcon name="close" size={16} color={colors.textSecondary} />
          )
        ) : (
          <NIcon name="clock" size={16} color={colors.warningDefault} />
        )}
        <NText
          variant="caption"
          color={decided ? colors.textSecondary : colors.warningDefault}
          style={{ textTransform: "uppercase" }}
        >
          {decided ? (approved ? "Approved" : "Rejected") : "Approval required"}
        </NText>
      </View>
      <NText
        variant="headingSm"
        color={colors.textPrimary}
        style={{ marginTop: 5 }}
      >
        {title}
      </NText>
      {decided ? (
        <Animated.View
          entering={FadeIn.duration(150)}
          accessibilityLiveRegion="polite"
        >
          <NText
            variant="small"
            color={colors.textSecondary}
            style={{ marginTop: 3 }}
          >
            {approved
              ? "You approved this. It runs under the workspace policy."
              : "You rejected this. Nothing was changed."}
          </NText>
        </Animated.View>
      ) : (
        <>
          {detail ? (
            <NText
              variant="small"
              color={colors.textSecondary}
              style={{ marginTop: 3 }}
            >
              {detail}
            </NText>
          ) : null}
          <Animated.View
            exiting={FadeOut.duration(120)}
            style={{ flexDirection: "row", gap: 10, marginTop: 12 }}
          >
            <Button
              size="sm"
              onPress={onApprove}
              loading={approving}
              disabled={rejecting}
            >
              Approve
            </Button>
            <Button
              size="sm"
              variant="secondary"
              onPress={onReject}
              loading={rejecting}
              disabled={approving}
            >
              Reject
            </Button>
          </Animated.View>
        </>
      )}
    </Animated.View>
  );
}

// ---------- Readable change ----------

const TAX_ROLE_WORDS = {
  TAX_PAYABLE: "Tax payable account",
  TAX_RECEIVABLE: "Tax receivable account",
} as const;

function stringifyPayload(value: unknown): string | null {
  if (value === undefined || value === null) return null;
  if (
    typeof value === "object" &&
    !Array.isArray(value) &&
    Object.keys(value).length === 0
  ) {
    return null;
  }
  try {
    return JSON.stringify(value, null, 2) ?? null;
  } catch {
    return null;
  }
}

function ReadableBlock({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={{ gap: 6 }}>
      <NText
        variant="label"
        color={colors.textPrimary}
        accessibilityRole="header"
      >
        {title}
      </NText>
      {children}
    </View>
  );
}

function ReadableAmountRow({
  label,
  value,
  strong = false,
  small = false,
}: {
  label: string;
  value: string;
  strong?: boolean;
  small?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const large = useLargeText();
  return (
    <View style={[styles.readableRow, large && styles.reportStacked]}>
      <NText
        variant={small ? "small" : "label"}
        color={strong ? colors.textPrimary : colors.textSecondary}
        style={{ flex: 1 }}
      >
        {label}
      </NText>
      <NText
        variant={small ? "small" : strong ? "strong" : "label"}
        color={colors.textPrimary}
        style={{ textAlign: "right" }}
      >
        {value}
      </NText>
    </View>
  );
}

function ReadableTechnical({ payload }: { payload: unknown }) {
  const { colors } = useTheme();
  const [open, setOpen] = React.useState(false);
  const json = stringifyPayload(payload);
  if (json === null) return null;
  return (
    <View style={{ gap: 6 }}>
      <Pressable
        accessibilityRole="button"
        accessibilityState={{ expanded: open }}
        onPress={() => setOpen((v) => !v)}
        style={{ minHeight: 44, justifyContent: "center" }}
      >
        <NText variant="label" color={colors.textSecondary}>
          Technical details
        </NText>
      </Pressable>
      {open ? (
        <View
          style={[
            styles.readableCode,
            { backgroundColor: colors.surfaceSecondary },
          ]}
        >
          <NText variant="mono" color={colors.textPrimary}>
            {json}
          </NText>
        </View>
      ) : null}
    </View>
  );
}

/**
 * What an AI write does, in words: before and after, the ledger accounts and
 * the tax effect, the rule that decided it, any text the model wrote (quoted
 * and labelled) and how to undo it. Never raw JSON: the staged payload sits
 * behind a closed "Technical details" control. With no readable change it says
 * so in one sentence. Mirrors the web `ReadablePreview`.
 */
export function ReadableChange({
  change,
  rule,
  technical,
  showHeadline = true,
}: {
  /** The parsed change; `null` when the preview cannot be shown in words. */
  change: ReadableView | null;
  /** The rule that allowed, held or refused the write; people only. */
  rule?: RuleWords | null;
  /** The staged payload, shown only when the person opens it. */
  technical?: unknown;
  /** A row that already names the change leaves the heading out. */
  showHeadline?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  if (change === null) {
    return (
      <View style={{ gap: 8 }}>
        <NText variant="body" color={colors.textPrimary}>
          This change cannot be shown in words.
        </NText>
        <ReadableTechnical payload={technical} />
      </View>
    );
  }
  const { currency, tax, accounts } = change;
  const unit = currency ?? "";
  return (
    <View style={{ gap: 16 }}>
      {showHeadline ? (
        <NText
          variant="heading"
          color={colors.textPrimary}
          accessibilityRole="header"
        >
          {change.headline}
        </NText>
      ) : null}

      {rule ? (
        <NText variant="label" color={colors.textPrimary}>
          {rule.text}
        </NText>
      ) : null}

      {tax?.kind === "effect" ? (
        <View style={{ gap: 4 }}>
          <ReadableAmountRow
            label="Before tax"
            value={formatMoney(tax.net, currency)}
          />
          <ReadableAmountRow
            label="Tax"
            value={formatMoney(tax.tax, currency)}
          />
          {tax.by_code.map((entry) => (
            <ReadableAmountRow
              key={entry.code}
              small
              label={
                entry.rate ? `${entry.code} at ${entry.rate}%` : entry.code
              }
              value={formatMoney(entry.tax, currency)}
            />
          ))}
          <ReadableAmountRow
            strong
            label="Total"
            value={formatMoney(tax.total, currency)}
          />
        </View>
      ) : change.amount !== null ? (
        <ReadableAmountRow
          strong
          label="Total"
          value={formatMoney(change.amount, currency)}
        />
      ) : null}

      {tax?.kind === "none" ? (
        <NText variant="label" color={colors.textSecondary}>
          {tax.reason}
        </NText>
      ) : null}

      {change.changes.length > 0 ? (
        <ReadableBlock title="What changes">
          {change.changes.map((entry, i) => (
            <View
              key={i}
              style={[
                styles.readableItem,
                { borderBottomColor: colors.borderDefault },
              ]}
            >
              <NText variant="label" color={colors.textPrimary}>
                {entry.subject}
              </NText>
              <NText variant="small" color={colors.textTertiary}>
                {entry.field}
              </NText>
              <ReadableAmountRow
                small
                label="Before"
                value={entry.before ?? "Empty"}
              />
              <ReadableAmountRow
                small
                label="After"
                value={entry.after ?? "Empty"}
              />
            </View>
          ))}
        </ReadableBlock>
      ) : null}

      {accounts?.kind === "none" ? (
        <NText variant="label" color={colors.textSecondary}>
          {accounts.reason}
        </NText>
      ) : null}
      {accounts?.kind === "touched" ? (
        <ReadableBlock title="Ledger accounts">
          {accounts.lines.map((line, i) => (
            <View
              key={i}
              style={[
                styles.readableItem,
                { borderBottomColor: colors.borderDefault },
              ]}
            >
              <NText variant="label" color={colors.textPrimary}>
                {`${line.number} ${line.name}`}
              </NText>
              {line.tax_role ? (
                <NText variant="small" color={colors.textTertiary}>
                  {TAX_ROLE_WORDS[line.tax_role]}
                </NText>
              ) : null}
              <ReadableAmountRow
                small
                label={`Debit ${unit}`.trim()}
                value={formatMoney(line.debit, currency)}
              />
              <ReadableAmountRow
                small
                label={`Credit ${unit}`.trim()}
                value={formatMoney(line.credit, currency)}
              />
            </View>
          ))}
          {accounts.more ? (
            <NText variant="small" color={colors.textSecondary}>
              {accounts.more}
            </NText>
          ) : null}
          <ReadableAmountRow
            strong
            label={`Total debit ${unit}`.trim()}
            value={formatMoney(accounts.total_debit, currency)}
          />
          <ReadableAmountRow
            strong
            label={`Total credit ${unit}`.trim()}
            value={formatMoney(accounts.total_credit, currency)}
          />
        </ReadableBlock>
      ) : null}

      {change.lines.length > 0 ? (
        <ReadableBlock title="Lines">
          <NText variant="small" color={colors.textTertiary}>
            Descriptions written by Copilot
          </NText>
          {change.lines.map((line, i) => (
            <View
              key={i}
              style={[
                styles.readableItem,
                { borderBottomColor: colors.borderDefault },
              ]}
            >
              <NText variant="label" color={colors.textPrimary}>
                {`\u201C${line.description}\u201D`}
              </NText>
              <ReadableAmountRow small label="Quantity" value={line.quantity} />
              <ReadableAmountRow
                small
                label="Unit price"
                value={formatMoney(line.unit_price, currency)}
              />
              {line.tax_code ? (
                <NText variant="small" color={colors.textTertiary}>
                  {`Tax code ${line.tax_code}`}
                </NText>
              ) : null}
              {line.discount_percent ? (
                <NText variant="small" color={colors.textTertiary}>
                  {`${line.discount_percent}% discount`}
                </NText>
              ) : null}
            </View>
          ))}
        </ReadableBlock>
      ) : null}

      {change.model_text.map((entry, i) => (
        <View key={i} style={{ gap: 4 }}>
          <NText variant="small" color={colors.textTertiary}>
            {`${entry.label} written by Copilot`}
          </NText>
          <View
            style={[
              styles.readableQuote,
              { borderLeftColor: colors.borderDefault },
            ]}
          >
            <NText variant="label" color={colors.textPrimary}>
              {`\u201C${entry.text}\u201D`}
            </NText>
          </View>
        </View>
      ))}

      {change.effect ? (
        <NText variant="label" color={colors.textPrimary}>
          {change.effect}
        </NText>
      ) : null}
      {change.undo ? (
        <NText variant="label" color={colors.textSecondary}>
          {change.undo}
        </NText>
      ) : null}

      <ReadableTechnical payload={technical} />
    </View>
  );
}

export function CopilotComposer({
  value,
  onChange,
  onSend,
  onAttach,
  attaching = false,
  sending = false,
  disabled = false,
  placeholder = "Message Copilot…",
  prompts,
  onPrompt,
}: {
  value: string;
  onChange: (value: string) => void;
  onSend: () => void;
  /** AIUX attach affordance — host mediates pick + upload. */
  onAttach?: () => void;
  attaching?: boolean;
  sending?: boolean;
  disabled?: boolean;
  placeholder?: string;
  prompts?: string[];
  onPrompt?: (prompt: string) => void;
}): React.JSX.Element {
  const { colors, typography } = useTheme();
  const canSend = value.trim().length > 0 && !sending && !disabled;
  return (
    <View
      style={[
        styles.composer,
        {
          backgroundColor: colors.surfacePrimary,
          borderColor: colors.borderDefault,
        },
      ]}
    >
      {prompts && prompts.length > 0 ? (
        <ScrollView
          horizontal
          showsHorizontalScrollIndicator={false}
          // A suggestion sends on the first tap, keyboard up or not.
          keyboardShouldPersistTaps="handled"
          style={{ marginBottom: 8 }}
        >
          <View style={{ flexDirection: "row", gap: 6 }}>
            {prompts.map((p) => (
              <Pressable
                key={p}
                accessibilityRole="button"
                hitSlop={slopFor(28)}
                onPress={() => onPrompt?.(p)}
                style={{
                  flexDirection: "row",
                  alignItems: "center",
                  gap: 5,
                  minHeight: 28,
                  paddingVertical: 4,
                  borderRadius: radius.full,
                  paddingHorizontal: 10,
                  backgroundColor: colors.surfaceSecondary,
                }}
              >
                <NIcon name="sparkles" size={12} color={colors.accentStrong} />
                <NText variant="caption" color={colors.textSecondary}>
                  {p}
                </NText>
              </Pressable>
            ))}
          </View>
        </ScrollView>
      ) : null}
      <View style={{ flexDirection: "row", alignItems: "flex-end", gap: 8 }}>
        {onAttach ? (
          attaching ? (
            <View
              style={{
                width: 36,
                height: 36,
                alignItems: "center",
                justifyContent: "center",
              }}
            >
              <Spinner size="small" />
            </View>
          ) : (
            <IconButton
              icon="upload"
              variant="ghost"
              accessibilityLabel="Attach a file"
              onPress={onAttach}
              disabled={disabled || sending}
            />
          )
        ) : null}
        <TextInput
          value={value}
          onChangeText={onChange}
          placeholder={placeholder}
          placeholderTextColor={colors.textTertiary}
          editable={!disabled && !sending}
          multiline
          style={{
            flex: 1,
            fontSize: typography.body.fontSize,
            lineHeight: typography.body.lineHeight,
            color: colors.textPrimary,
            paddingVertical: 4,
            maxHeight: 110,
          }}
          accessibilityLabel="Message Copilot"
        />
        <Button
          size="sm"
          onPress={onSend}
          loading={sending}
          disabled={!canSend}
        >
          Send
        </Button>
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  readableRow: {
    flexDirection: "row",
    alignItems: "flex-start",
    justifyContent: "space-between",
    gap: 16,
  },
  readableItem: {
    gap: 2,
    paddingBottom: 8,
    borderBottomWidth: 1,
  },
  readableQuote: {
    borderLeftWidth: 2,
    paddingLeft: 12,
  },
  readableCode: {
    borderRadius: radius.sm,
    padding: 12,
  },
  flowLegend: { flexDirection: "row", gap: 16, marginBottom: 8 },
  flowKey: { flexDirection: "row", alignItems: "center", gap: 6 },
  flowSwatch: { width: 12, height: 12, borderRadius: 3 },
  flowMonth: { paddingVertical: 6, gap: 3 },
  flowLine: { flexDirection: "row", alignItems: "center", gap: 8 },
  flowTrack: { flex: 1, height: 8 },
  flowBar: { height: 8, borderRadius: 3 },
  flowValue: { minWidth: 148, textAlign: "right" },
  // Never less than its figure needs at the usual size, and shared out when
  // there is more room.
  reportFigure: { width: 108, flexShrink: 0, textAlign: "right" },
  reportStacked: { flexDirection: "column", alignItems: "stretch", gap: 2 },
  reportUnder: {
    flexDirection: "row",
    justifyContent: "space-between",
    gap: 8,
  },
  reportHead: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    paddingBottom: 6,
  },
  reportRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    paddingVertical: 7,
  },
  bubble: {
    maxWidth: "88%",
    borderRadius: radius.md,
    paddingHorizontal: 12,
    paddingVertical: 8,
  },
  toolMark: {
    width: 18,
    height: 18,
    alignItems: "center",
    justifyContent: "center",
  },
  toolCard: {
    borderRadius: radius.card,
    padding: 10,
    marginVertical: 4,
  },
  approval: {
    borderRadius: radius.card,
    borderWidth: 1,
    padding: 14,
    marginVertical: 6,
  },
  composer: {
    borderRadius: radius.control,
    borderWidth: 1,
    padding: 10,
  },
});
