import * as React from "react";

import { cn } from "../lib/utils";
import { Badge, type BadgeTone } from "../components/badge";
import { Button, IconButton } from "../components/button";
import { Icon } from "../components/icon";
import { PromptChip } from "../components/rows";
import { Surface, Text } from "../components/surface";
import type { IconName } from "@finops/icons";

export interface CopilotToolCardProps extends React.HTMLAttributes<HTMLDivElement> {
  name: string;
  status: { label: string; tone: BadgeTone };
  /** e.g. "ledger.read · 240ms" */
  meta?: string;
  icon?: IconName;
}

/** CopilotToolCard — Figma organism: r16 surface/secondary pad y12 x8;
 * sparkles16 + tool name 12/18 medium + status Badge; meta 11/16 tertiary. */
export function CopilotToolCard({
  name,
  status,
  meta,
  icon = "sparkles",
  className,
  style,
  ...props
}: CopilotToolCardProps) {
  return (
    <Surface
      tone="secondary"
      radius="lg"
      className={className}
      style={{ padding: "12px 8px", ...style }}
      {...props}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
        <Icon name={icon} size={16} style={{ color: "var(--lm-accent-strong)" }} />
        <Text variant="smallMedium" color="primary" style={{ flex: 1, minWidth: 0 }} truncate>
          {name}
        </Text>
        <Badge tone={status.tone}>{status.label}</Badge>
      </div>
      {meta ? (
        <Text variant="caption" color="tertiary" style={{ display: "block", marginTop: 6 }}>
          {meta}
        </Text>
      ) : null}
    </Surface>
  );
}

export interface CopilotApprovalCardProps extends React.HTMLAttributes<HTMLDivElement> {
  /** e.g. "Post journal entry" */
  title: string;
  /** Detail line(s) describing the staged write. */
  detail?: string;
  approving?: boolean;
  rejecting?: boolean;
  onApprove?: () => void;
  onReject?: () => void;
}

/** CopilotApprovalCard — Figma organism: r16 warning/subtle + warning
 * border: "Approval required" label, title 15/22, detail 12/18 secondary,
 * Approve primary MD + Reject secondary MD. */
export function CopilotApprovalCard({
  title,
  detail,
  approving = false,
  rejecting = false,
  onApprove,
  onReject,
  className,
  style,
  ...props
}: CopilotApprovalCardProps) {
  return (
    <div
      className={cn("fu-reset", className)}
      style={{
        borderRadius: "var(--lm-radius-card)",
        background: "var(--lm-warning-subtle)",
        border: "1px solid var(--lm-warning-default)",
        padding: 14,
        ...style,
      }}
      {...props}
    >
      <Text
        variant="caption"
        style={{ color: "var(--lm-warning-default)", textTransform: "uppercase" }}
      >
        Approval required
      </Text>
      <Text variant="headingSm" color="primary" style={{ display: "block", marginTop: 6 }}>
        {title}
      </Text>
      {detail ? (
        <Text variant="small" color="secondary" style={{ display: "block", marginTop: 4 }}>
          {detail}
        </Text>
      ) : null}
      <div style={{ display: "flex", gap: 10, marginTop: 14 }}>
        <Button size="md" onClick={onApprove} loading={approving} disabled={rejecting}>
          Approve
        </Button>
        <Button
          size="md"
          variant="secondary"
          onClick={onReject}
          loading={rejecting}
          disabled={approving}
        >
          Reject
        </Button>
      </div>
    </div>
  );
}

export interface CopilotComposerProps
  extends Omit<React.HTMLAttributes<HTMLDivElement>, "onChange"> {
  value: string;
  onChange: (value: string) => void;
  onSend: () => void;
  sending?: boolean;
  disabled?: boolean;
  placeholder?: string;
  /** Suggestion chips above the input row. */
  prompts?: string[];
  onPrompt?: (prompt: string) => void;
}

/** CopilotComposer — Figma organism: r16 surface/primary border;
 * placeholder 14/20 tertiary; PromptChip row + Send primary SM. */
export function CopilotComposer({
  value,
  onChange,
  onSend,
  sending = false,
  disabled = false,
  placeholder = "Ask LedgerMind…",
  prompts,
  onPrompt,
  className,
  style,
  ...props
}: CopilotComposerProps) {
  const submit = () => {
    if (value.trim() && !sending && !disabled) onSend();
  };
  return (
    <Surface
      tone="primary"
      radius="lg"
      bordered
      className={className}
      style={{ padding: 12, ...style }}
      {...props}
    >
      {prompts && prompts.length > 0 ? (
        <div
          className="fu-reset"
          style={{
            display: "flex",
            gap: 8,
            overflowX: "auto",
            paddingBottom: 10,
            scrollbarWidth: "none",
          }}
        >
          {prompts.map((p) => (
            <PromptChip key={p} onClick={() => onPrompt?.(p)}>
              {p}
            </PromptChip>
          ))}
        </div>
      ) : null}
      <div style={{ display: "flex", alignItems: "flex-end", gap: 10 }}>
        <textarea
          value={value}
          onChange={(e) => onChange(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              submit();
            }
          }}
          placeholder={placeholder}
          disabled={disabled || sending}
          rows={2}
          aria-label="Message Copilot"
          style={{
            flex: 1,
            resize: "none",
            border: "none",
            outline: "none",
            background: "transparent",
            color: "var(--lm-text-primary)",
            fontFamily: "inherit",
            fontSize: 14,
            lineHeight: "20px",
            padding: "6px 2px",
          }}
        />
        <Button size="sm" onClick={submit} loading={sending} disabled={!value.trim() || disabled}>
          Send
        </Button>
      </div>
    </Surface>
  );
}

export interface CopilotWorkspaceProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Left rail — conversation list + new-chat action. Inline on desktop;
   * on ≤940 it becomes the "list" view (see `mobileView`). */
  rail: React.ReactNode;
  /** ≤940 only: "list" shows the rail full-width, "thread" shows the
   * conversation. Ignored on desktop where both panes render side by side. */
  mobileView?: "list" | "thread";
  /** Conversation title + meta row rendered above the thread (desktop). */
  header?: React.ReactNode;
  /** Message stream area. */
  children: React.ReactNode;
  composer?: React.ReactNode;
  /** children fill the thread body edge-to-edge (self-scrolling surfaces like
   * the AIUX conversation) instead of the default padded scroll area. */
  fill?: boolean;
  onClose?: () => void;
}

/** CopilotWorkspace — Figma organism: dedicated full-bleed screen —
 * left rail 260w surface/secondary + thread (header, divider, messages,
 * composer). Fills the content area edge-to-edge; not a floating card. */
export function CopilotWorkspace({
  rail,
  mobileView,
  header,
  children,
  composer,
  fill = false,
  onClose,
  className,
  style,
  ...props
}: CopilotWorkspaceProps) {
  return (
    <div
      className={className ? `fu-copilot-workspace ${className}` : "fu-copilot-workspace"}
      style={{
        display: "flex",
        flex: 1,
        minHeight: 0,
        height: "100%",
        overflow: "hidden",
        background: "var(--lm-surface-primary)",
        ...style,
      }}
      data-mobile-view={mobileView}
      {...props}
    >
      <div
        className="fu-scroll fu-copilot-rail"
        style={{
          width: 260,
          flex: "none",
          background: "var(--lm-surface-secondary)",
          borderRight: "1px solid var(--lm-border-default)",
          padding: "16px 14px",
          overflowY: "auto",
          flexDirection: "column",
          gap: 8,
          display: "flex",
        }}
      >
        {rail}
      </div>
      <div
        className="fu-reset fu-copilot-thread"
        style={{ flex: 1, display: "flex", flexDirection: "column", minWidth: 0 }}
      >
        {header ? (
          <div className="fu-copilot-header">
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 12,
                padding: "14px 20px 12px",
              }}
            >
              {header}
              {onClose ? (
                <IconButton
                  icon="close"
                  aria-label="Close Copilot"
                  variant="ghost"
                  size="sm"
                  onClick={onClose}
                />
              ) : null}
            </div>
            <div style={{ height: 1, background: "var(--lm-border-default)" }} />
          </div>
        ) : null}
        <div
          className={fill ? undefined : "fu-scroll"}
          style={
            fill
              ? { flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }
              : { flex: 1, overflowY: "auto", padding: "14px 20px" }
          }
        >
          {children}
        </div>
        {composer !== undefined && composer !== null ? (
          <div style={{ padding: "12px 20px 18px" }}>{composer}</div>
        ) : null}
      </div>
    </div>
  );
}

export interface CopilotMessageProps extends React.HTMLAttributes<HTMLDivElement> {
  role: "user" | "assistant";
  children: React.ReactNode;
}

/** Message row — user = left-aligned accent/subtle r16 band (Figma),
 * assistant = plain text. */
export function CopilotMessage({
  role,
  children,
  className,
  style,
  ...props
}: CopilotMessageProps) {
  const user = role === "user";
  return (
    <div
      className={cn("fu-reset", className)}
      style={{
        display: "flex",
        justifyContent: "flex-start",
        padding: "6px 0",
        ...style,
      }}
      {...props}
    >
      <div
        className="fu-reset"
        style={{
          maxWidth: "88%",
          ...(user
            ? {
                background: "var(--lm-accent-subtle)",
                borderRadius: 12,
                padding: "12px 14px",
              }
            : { padding: "4px 0" }),
        }}
      >
        <Text variant={user ? "small" : "body"} color="primary" style={{ whiteSpace: "pre-wrap" }}>
          {children}
        </Text>
      </div>
    </div>
  );
}
