import React from "react";
import {
  Pressable,
  ScrollView,
  StyleSheet,
  TextInput,
  View,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import type { IconName } from "@finops/icons";
import { displayMoney, scaledMoney } from "@finops/api-client";
import type { ReadableView, RuleWords } from "@finops/api-client";

import {
  Badge,
  Button,
  Card,
  IconButton,
  NIcon,
  NText,
  SearchField,
  Spinner,
} from "./atoms";
import { EmptyState, ErrorState, RowSkeleton } from "./molecules";
import { useTheme } from "./theme";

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
          <NText variant="title" color={colors.textPrimary}>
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
  children,
  style,
}: {
  title?: string;
  subtitle?: string;
  aside?: React.ReactNode;
  children: React.ReactNode;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Card style={style}>
      {title || aside ? (
        <View
          style={{
            flexDirection: "row",
            alignItems: "flex-start",
            marginBottom: 10,
          }}
        >
          <View style={{ flex: 1, minWidth: 0 }}>
            {title ? (
              <NText variant="headingSm" color={colors.textPrimary}>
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
        </View>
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
  children,
  style,
}: {
  title?: string;
  subtitle?: string;
  aside?: React.ReactNode;
  filter?: DataCardFilter;
  loading?: boolean;
  error?: { message: string } | null;
  onRetry?: () => void;
  empty?: { title: string; body?: string; action?: React.ReactNode } | null;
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
        icon="inbox"
        title={empty?.title ?? "Nothing here yet"}
        body={empty?.body}
        action={empty?.action}
      />
    );
  }
  return (
    <CardShell title={title} subtitle={subtitle} aside={aside} style={style}>
      {filter ? (
        <View style={{ marginBottom: 8 }}>
          <SearchField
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

/** Figma cash-flow bar chart — paired in/out columns scaled with bigint
 * ratios (no float on money). */
export function CashFlowCard({
  title = "Cash flow",
  subtitle,
  series,
}: {
  title?: string;
  subtitle?: string;
  series: Array<[inflow: string, outflow: string]>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const maxScaled = series.reduce((acc, [inn, out]) => {
    const a = scaledMoney(inn);
    const b = scaledMoney(out);
    return acc > (a > b ? a : b) ? acc : a > b ? a : b;
  }, 0n);
  const heightFor = (value: string): number => {
    if (maxScaled === 0n) return 4;
    const scaled = scaledMoney(value);
    const pct = Number((scaled * 1000n) / maxScaled) / 10;
    return Math.max(4, Math.round((pct / 100) * 96));
  };
  return (
    <CardShell title={title} subtitle={subtitle}>
      {series.length === 0 ? (
        <EmptyState
          title="No cash-flow data"
          body="Postings render here once the ledger has activity."
        />
      ) : (
        <View style={styles.chart}>
          {series.map(([inn, out], i) => (
            <View key={i} style={styles.chartCol}>
              <View
                style={{ flexDirection: "row", alignItems: "flex-end", gap: 2 }}
              >
                <View
                  style={{
                    width: 7,
                    height: heightFor(inn),
                    borderRadius: 3,
                    backgroundColor: colors.accentDefault,
                  }}
                />
                <View
                  style={{
                    width: 7,
                    height: heightFor(out),
                    borderRadius: 3,
                    backgroundColor: colors.borderStrong,
                  }}
                />
              </View>
            </View>
          ))}
        </View>
      )}
    </CardShell>
  );
}

export interface ReportRow {
  accountNumber: string;
  accountName: string;
  amounts: string[];
}

export function FinancialReport({
  title,
  subtitle,
  columns,
  sections,
  totals,
  loading = false,
}: {
  title: string;
  subtitle?: string;
  columns: string[];
  sections: Array<{ name: string; rows: ReportRow[]; total?: string[] }>;
  totals?: string[];
  loading?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <CardShell title={title} subtitle={subtitle}>
      {loading ? (
        <Spinner />
      ) : (
        <View>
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
                style={{ width: 104, flexShrink: 0, textAlign: "right" }}
                numberOfLines={1}
              >
                {c}
              </NText>
            ))}
          </View>
          {sections.map((section) => (
            <View key={section.name}>
              <NText
                variant="smallMedium"
                color={colors.textSecondary}
                style={{ marginTop: 10, marginBottom: 2 }}
              >
                {section.name}
              </NText>
              {section.rows.map((row) => (
                <View key={row.accountNumber} style={styles.reportRow}>
                  <NText
                    variant="small"
                    color={colors.textPrimary}
                    style={{ flex: 1, minWidth: 0 }}
                    numberOfLines={1}
                  >
                    {row.accountNumber} · {row.accountName}
                  </NText>
                  {row.amounts.map((a, i) => (
                    <NText
                      key={i}
                      variant="smallMedium"
                      color={colors.textPrimary}
                      style={{ width: 104, flexShrink: 0, textAlign: "right" }}
                      numberOfLines={1}
                      adjustsFontSizeToFit
                      minimumFontScale={0.72}
                    >
                      {displayMoney(a)}
                    </NText>
                  ))}
                </View>
              ))}
              {section.total ? (
                <View
                  style={[
                    styles.reportRow,
                    { borderTopWidth: 1, borderTopColor: colors.borderDefault },
                  ]}
                >
                  <NText
                    variant="smallMedium"
                    color={colors.textPrimary}
                    style={{ flex: 1 }}
                  >
                    Total
                  </NText>
                  {section.total.map((a, i) => (
                    <NText
                      key={i}
                      variant="smallMedium"
                      color={colors.textPrimary}
                      style={{ width: 104, flexShrink: 0, textAlign: "right" }}
                      numberOfLines={1}
                      adjustsFontSizeToFit
                      minimumFontScale={0.72}
                    >
                      {displayMoney(a)}
                    </NText>
                  ))}
                </View>
              ) : null}
            </View>
          ))}
          {totals && totals.length > 0 ? (
            <View
              style={[
                styles.reportRow,
                {
                  borderTopWidth: 1,
                  borderTopColor: colors.borderStrong,
                  marginTop: 8,
                },
              ]}
            >
              <NText
                variant="bodyMedium"
                color={colors.textPrimary}
                style={{ flex: 1 }}
              >
                Total
              </NText>
              {totals.map((a, i) => (
                <NText
                  key={i}
                  variant="bodyMedium"
                  color={colors.textPrimary}
                  style={{ width: 112, flexShrink: 0, textAlign: "right" }}
                  numberOfLines={1}
                  adjustsFontSizeToFit
                  minimumFontScale={0.72}
                >
                  {displayMoney(a)}
                </NText>
              ))}
            </View>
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

export function CopilotToolCard({
  name,
  status,
  meta,
  icon = "sparkles",
}: {
  name: string;
  status: { label: string; tone: "success" | "info" | "neutral" };
  meta?: string;
  icon?: IconName;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[styles.toolCard, { backgroundColor: colors.surfaceSecondary }]}
    >
      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        <NIcon name={icon} size={15} color={colors.accentStrong} />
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

export function CopilotApprovalCard({
  title,
  detail,
  approving,
  rejecting,
  onApprove,
  onReject,
}: {
  title: string;
  detail?: string;
  approving?: boolean;
  rejecting?: boolean;
  onApprove?: () => void;
  onReject?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[
        styles.approval,
        {
          backgroundColor: colors.warningSubtle,
          borderColor: colors.warningDefault,
        },
      ]}
    >
      <NText
        variant="caption"
        color={colors.warningDefault}
        style={{ textTransform: "uppercase" }}
      >
        Approval required
      </NText>
      <NText
        variant="headingSm"
        color={colors.textPrimary}
        style={{ marginTop: 5 }}
      >
        {title}
      </NText>
      {detail ? (
        <NText
          variant="small"
          color={colors.textSecondary}
          style={{ marginTop: 3 }}
        >
          {detail}
        </NText>
      ) : null}
      <View style={{ flexDirection: "row", gap: 10, marginTop: 12 }}>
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
      </View>
    </View>
  );
}

// ---------- Readable change ----------

const TAX_ROLE_WORDS = {
  TAX_PAYABLE: "Tax payable account",
  TAX_RECEIVABLE: "Tax receivable account",
} as const;

/** An amount exactly as the server wrote it, then the currency code. It is
 * never parsed, rounded or grouped: the digits on screen are the digits sent. */
function exactMoney(value: string, currency: string | null): string {
  return currency ? `${value} ${currency}` : value;
}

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
  return (
    <View style={styles.readableRow}>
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
            value={exactMoney(tax.net, currency)}
          />
          <ReadableAmountRow
            label="Tax"
            value={exactMoney(tax.tax, currency)}
          />
          {tax.by_code.map((entry) => (
            <ReadableAmountRow
              key={entry.code}
              small
              label={
                entry.rate ? `${entry.code} at ${entry.rate}%` : entry.code
              }
              value={exactMoney(entry.tax, currency)}
            />
          ))}
          <ReadableAmountRow
            strong
            label="Total"
            value={exactMoney(tax.total, currency)}
          />
        </View>
      ) : change.amount !== null ? (
        <ReadableAmountRow
          strong
          label="Total"
          value={exactMoney(change.amount, currency)}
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
                value={line.debit}
              />
              <ReadableAmountRow
                small
                label={`Credit ${unit}`.trim()}
                value={line.credit}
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
            value={accounts.total_debit}
          />
          <ReadableAmountRow
            strong
            label={`Total credit ${unit}`.trim()}
            value={accounts.total_credit}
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
                value={exactMoney(line.unit_price, currency)}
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
  placeholder = "Ask LedgerMind…",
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
          style={{ marginBottom: 8 }}
        >
          <View style={{ flexDirection: "row", gap: 6 }}>
            {prompts.map((p) => (
              <Pressable
                key={p}
                onPress={() => onPrompt?.(p)}
                style={{
                  flexDirection: "row",
                  alignItems: "center",
                  gap: 5,
                  height: 28,
                  borderRadius: 999,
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
    borderRadius: 8,
    padding: 12,
  },
  chart: {
    flexDirection: "row",
    alignItems: "flex-end",
    justifyContent: "space-between",
    height: 100,
    paddingTop: 8,
  },
  chartCol: { flex: 1, alignItems: "center" },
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
    borderRadius: 16,
    paddingHorizontal: 12,
    paddingVertical: 8,
  },
  toolCard: {
    borderRadius: 14,
    padding: 10,
    marginVertical: 4,
  },
  approval: {
    borderRadius: 16,
    borderWidth: 1,
    padding: 14,
    marginVertical: 6,
  },
  composer: {
    borderRadius: 16,
    borderWidth: 1,
    padding: 10,
  },
});
