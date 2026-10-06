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
