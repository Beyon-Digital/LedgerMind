import { type ComponentProps, useEffect, useRef, useState } from "react";

import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { Badge } from "@astryxdesign/core/Badge";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { MoreMenu } from "@astryxdesign/core/MoreMenu";
import { Text } from "@astryxdesign/core/Text";
import {
  Cloud,
  FlaskConical,
  HardDrive,
  type LucideIcon,
  MessagesSquare,
  Pencil,
  Plug,
  PlugZap,
  Plus,
  Power,
  PowerOff,
  Sparkles,
  Star,
  Trash2,
} from "lucide-react";

import { ActionDialog } from "@/components/ActionDialog";
import { type Column, DataTable } from "@/components/DataTable";
import { type EmptyBlock, ErrorNotice } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { EnabledBadge } from "@/components/StatusBadge";
import { NameCell } from "@/components/Visual";
import { useBreakpoint, useTouchSize } from "@/lib/breakpoint";
import { sentenceCase } from "@/lib/format";
import { useAiPresets, useProviderMutations, useProviders } from "@/lib/queries";
import type { Provider, ProviderTestResult } from "@/lib/types";

import { providerMessage } from "./provider-message";
import { ProviderCards } from "./ProviderCards";
import { ProviderDialog } from "./ProviderDialog";
import { KIND_LABEL, WIRE_API_LABEL, isLocalEndpoint, pricingSummary, wireApiOf } from "./presets";

type Dialog =
  | { kind: "add" }
  | { kind: "edit"; provider: Provider }
  | { kind: "default"; provider: Provider }
  | { kind: "delete"; provider: Provider };

/** The picture for what a provider is: a test double, on this machine, or a hosted API. */
function providerIcon(provider: Provider): LucideIcon {
  if (provider.kind === "mock") return FlaskConical;
  if (isLocalEndpoint(provider.endpoint)) return HardDrive;
  if (provider.kind === "azure_openai") return Cloud;
  return provider.kind === "anthropic" ? MessagesSquare : Plug;
}

interface TestOutcome {
  provider: Provider;
  result?: ProviderTestResult;
  error?: unknown;
}

export function AiProvidersPage() {
  const touch = useTouchSize();
  const layout = useBreakpoint();
  const query = useProviders();
  const presets = useAiPresets();
  const { update, setDefault, test, remove } = useProviderMutations();
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [outcome, setOutcome] = useState<TestOutcome | null>(null);
  const [actionError, setActionError] = useState<unknown>(null);
  const [testingId, setTestingId] = useState<string | null>(null);
  const rows = query.data?.items ?? [];
  // The result sits above the list, which may be scrolled away from it.
  const report = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (outcome) report.current?.scrollIntoView?.({ block: "nearest" });
  }, [outcome]);
  const close = () => {
    setDialog(null);
    setDefault.reset();
    remove.reset();
  };

  const runTest = (provider: Provider) => {
    setTestingId(provider.id);
    setOutcome(null);
    test.mutate(provider.id, {
      onSuccess: (result) => setOutcome({ provider, result }),
      onError: (error) => setOutcome({ provider, error }),
      onSettled: () => setTestingId(null),
    });
  };
  const toggleEnabled = (provider: Provider) => {
    setActionError(null);
    update.mutate({ id: provider.id, enabled: !provider.enabled }, { onError: setActionError });
  };

  const presetLabel = (provider: Provider): string => {
    const preset = provider.preset ? presets.data?.find((p) => p.id === provider.preset) : null;
    return preset?.label ?? KIND_LABEL[provider.kind] ?? sentenceCase(provider.kind);
  };

  const columns: Column<AiRow>[] = [
    {
      key: "label",
      header: "Provider",
      card: "title",
      minWidth: 220,
      cardRender: (provider) => (
        <NameCell icon={providerIcon(provider)} tone={provider.enabled ? "accent" : "muted"}>
          <Text weight="medium">{provider.label}</Text>
        </NameCell>
      ),
      render: (provider) => (
        <NameCell icon={providerIcon(provider)} tone={provider.enabled ? "accent" : "muted"}>
          <VStack gap={0.5}>
            <Text weight="medium">{provider.label}</Text>
            <Text type="supporting">{provider.code}</Text>
          </VStack>
        </NameCell>
      ),
    },
    {
      key: "kind",
      header: "Kind",
      render: (provider) => <Text>{presetLabel(provider)}</Text>,
    },
    {
      key: "wire_api",
      header: "API style",
      render: (provider) => (
        <Text>
          {provider.kind === "mock" ? "Not applicable" : WIRE_API_LABEL[wireApiOf(provider)]}
        </Text>
      ),
    },
    {
      key: "limits",
      header: "Limits",
      card: "hidden",
      render: (provider) => (
        <Text type="supporting">
          {provider.kind === "mock"
            ? "Not applicable"
            : [
                `${(provider.max_output_tokens ?? 4096).toLocaleString("en-US")} output`,
                provider.context_window
                  ? `${provider.context_window.toLocaleString("en-US")} context`
                  : null,
              ]
                .filter(Boolean)
                .join(" · ")}
        </Text>
      ),
    },
    {
      key: "credits",
      header: "Credits per 1k tokens",
      render: (provider) => (
        <Text type="supporting" className="nowrap" hasTabularNumbers>
          {pricingSummary(provider)}
        </Text>
      ),
    },
    {
      key: "models",
      header: "Models",
      card: "hidden",
      render: (provider) => (
        <Text type="supporting">
          {provider.model_ids.length > 0 ? provider.model_ids.join(", ") : "None listed"}
        </Text>
      ),
    },
    {
      key: "status",
      header: "Status",
      card: "badge",
      render: (provider) => (
        <HStack gap={2} wrap="wrap">
          <EnabledBadge enabled={provider.enabled} />
          {provider.is_default ? (
            <Badge variant="info" label="Default" icon={<Star aria-hidden="true" />} />
          ) : null}
        </HStack>
      ),
    },
    {
      key: "key",
      header: "API key",
      render: (provider) => (
        <Text type="supporting">
          {provider.has_secret
            ? `Stored${provider.secret_hint ? `, ends in ${provider.secret_hint}` : ""}`
            : "Not set"}
        </Text>
      ),
    },
    {
      key: "actions",
      header: "",
      align: "end",
      minWidth: 230,
      card: "actions",
      render: (provider) => (
        <HStack gap={1} hAlign="end">
          <Button
            label="Test connection"
            size={touch === "lg" ? "lg" : "sm"}
            variant="ghost"
            icon={<PlugZap aria-hidden="true" />}
            isLoading={testingId === provider.id}
            onClick={() => runTest(provider)}
          />
          <MoreMenu
            label={`Actions for ${provider.label}`}
            size={touch === "lg" ? "lg" : "sm"}
            placement="below"
            presentation="adaptive"
            alignment="end"
            items={[
              {
                label: "Edit",
                icon: Pencil,
                onClick: () => setDialog({ kind: "edit", provider }),
              },
              {
                label: provider.enabled ? "Disable" : "Enable",
                icon: provider.enabled ? PowerOff : Power,
                onClick: () => toggleEnabled(provider),
              },
              {
                label: "Set as default",
                icon: Star,
                isDisabled: provider.is_default || !provider.enabled,
                onClick: () => setDialog({ kind: "default", provider }),
              },
              { type: "divider" },
              {
                label: "Delete",
                icon: Trash2,
                onClick: () => setDialog({ kind: "delete", provider }),
              },
            ]}
          />
        </HStack>
      ),
    },
  ];

  const empty: ComponentProps<typeof EmptyBlock> = {
    title: "No AI providers configured.",
    icon: <Sparkles aria-hidden="true" />,
    action: (
      <Button
        label="Add provider"
        variant="secondary"
        size={touch}
        icon={<Plus aria-hidden="true" />}
        onClick={() => setDialog({ kind: "add" })}
      />
    ),
  };

  return (
    <VStack gap={6}>
      <PageHeader
        title="AI providers"
        actions={
          <Button
            label="Add provider"
            variant="primary"
            size={touch}
            icon={<Plus aria-hidden="true" />}
            onClick={() => setDialog({ kind: "add" })}
          />
        }
      />
      <div role="status" aria-live="polite" ref={report}>
        {outcome ? (
          outcome.error ? (
            <ErrorNotice error={outcome.error} title={`Test of ${outcome.provider.label} failed`} />
          ) : outcome.result ? (
            <Banner
              status={outcome.result.ok ? "success" : "error"}
              title={`${outcome.provider.label}: ${outcome.result.ok ? "connection ok" : "connection failed"}, ${outcome.result.latency_ms} ms`}
              description={providerMessage(outcome.result.detail)}
              isDismissable
              onDismiss={() => setOutcome(null)}
              collapsible={false}
            />
          ) : null
        ) : null}
        {actionError ? (
          <ErrorNotice error={actionError} title="Could not update the provider" />
        ) : null}
      </div>
      {layout === "desktop" && rows.length > 0 ? (
        <>
          <ProviderCards columns={columns} rows={rows} />
          {query.error ? (
            <ErrorNotice
              error={query.error}
              title="Could not load AI providers"
              onRetry={() => void query.refetch()}
            />
          ) : null}
        </>
      ) : (
        <DataTable
          label="AI providers"
          presentation="cards"
          columns={columns}
          rows={rows}
          getRowId={(provider) => provider.id}
          onRowActivate={(provider) => setDialog({ kind: "edit", provider })}
          isPending={query.isPending}
          error={query.error}
          onRetry={() => void query.refetch()}
          empty={empty}
        />
      )}
      {dialog?.kind === "add" ? <ProviderDialog onClose={close} /> : null}
      {dialog?.kind === "edit" ? (
        <ProviderDialog provider={dialog.provider} onClose={close} />
      ) : null}
      {dialog?.kind === "default" ? (
        <ActionDialog
          title="Set default provider"
          description={`Use ${dialog.provider.label} for all copilot requests. This applies to the running API immediately.`}
          confirmLabel="Set as default"
          isPending={setDefault.isPending}
          error={setDefault.error}
          onClose={close}
          onConfirm={() => setDefault.mutate(dialog.provider.id, { onSuccess: close })}
        />
      ) : null}
      {dialog?.kind === "delete" ? (
        <ActionDialog
          title="Delete AI provider"
          description={`Delete ${dialog.provider.label} and its stored key? The default provider cannot be deleted.`}
          confirmLabel="Delete provider"
          destructive
          isPending={remove.isPending}
          error={remove.error}
          onClose={close}
          onConfirm={() => remove.mutate(dialog.provider.id, { onSuccess: close })}
        />
      ) : null}
    </VStack>
  );
}

type AiRow = Provider;
