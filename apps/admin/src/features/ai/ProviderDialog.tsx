import { type FormEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Heading } from "@astryxdesign/core/Heading";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { Boxes, Cable, Sparkles } from "lucide-react";

import { ErrorNotice } from "@/components/Feedback";
import { FormDialog } from "@/components/FormDialog";
import { ResponsiveDialog } from "@/components/ResponsiveDialog";
import { IconChip, SectionTitle } from "@/components/Visual";
import { useBreakpoint } from "@/lib/breakpoint";
import { trimDecimal } from "@/lib/credits";
import { useAiPresets, useDiscoverModels, useProviderMutations, useProviders } from "@/lib/queries";
import type { DiscoverModelsInput, Preset, Provider, ProviderInput } from "@/lib/types";

import {
  type Connection,
  ConnectionFields,
  type ConnectionErrors,
  capabilitiesToSend,
  parseLimit,
  validateConnection,
} from "./ConnectionFields";
import { type Discovery, ModelPicker } from "./ModelPicker";
import { PresetPicker } from "./PresetPicker";
import {
  KIND_LABEL,
  type ProviderShape,
  modelsRequired,
  shapeFromPreset,
  shapeFromProvider,
  uniqueCode,
} from "./presets";

export { deploymentProblem, endpointProblem } from "./provider-rules";

const STEPS = ["Provider", "Connect", "Models"] as const;
/** One picture per step, beside its heading. */
const STEP_ICONS = [Sparkles, Cable, Boxes] as const;
const MODELS_REQUIRED_MESSAGE = "Add at least one model ID, for example gpt-4o-mini.";

/** The discovery request for the current form. The key is sent only when one was typed. */
function discoverInput(
  shape: ProviderShape,
  value: Connection,
  providerId?: string,
): DiscoverModelsInput {
  const endpoint = value.endpoint.trim();
  const apiVersion = value.apiVersion.trim();
  return {
    kind: shape.kind,
    ...(endpoint ? { endpoint } : {}),
    ...(shape.kind === "azure_openai" && apiVersion ? { api_version: apiVersion } : {}),
    ...(value.apiKey ? { api_key: value.apiKey } : providerId ? { provider_id: providerId } : {}),
  };
}

function useDiscovery(shape: ProviderShape) {
  const discover = useDiscoverModels();
  // The mutation is dropped on unmount, and its variables (which may hold a typed key) with it.
  const { reset } = discover;
  useEffect(() => reset, [reset]);
  const discovery: Discovery = discover.isPending
    ? { status: "pending" }
    : discover.isError
      ? { status: "error", error: discover.error }
      : discover.isSuccess
        ? {
            status: "success",
            models: discover.data.models,
            host: discover.data.host,
            truncated: discover.data.truncated,
          }
        : shape.supportsDiscovery
          ? { status: "idle" }
          : { status: "unsupported" };
  return { discover, discovery };
}

/** Moves focus to the first field marked invalid once the errors have rendered. */
function focusFirstInvalid(root: HTMLElement | null) {
  window.setTimeout(() => {
    const field = root?.querySelector<HTMLElement>('[aria-invalid="true"]');
    field?.focus();
    // Centre it so the message under the field is not hidden by the pinned footer.
    field?.scrollIntoView?.({ block: "center" });
  }, 0);
}

/** "Step 2 of 3" with the three step names. The current one is marked for assistive tech. */
function WizardProgress({ step }: { step: number }) {
  return (
    <ol className="wizard-steps" aria-label="Progress">
      {STEPS.map((name, index) => (
        <li
          key={name}
          className="wizard-step-item"
          data-state={index < step ? "done" : index === step ? "current" : "todo"}
          aria-current={index === step ? "step" : undefined}
        >
          <Text type="supporting" weight={index === step ? "medium" : "normal"}>
            {index + 1}. {name}
          </Text>
        </li>
      ))}
    </ol>
  );
}

/** Create sends only what was set, so an empty field keeps the platform default. */
function limitsForCreate(conn: Connection): Partial<ProviderInput> {
  const output = parseLimit(conn.maxOutputTokens);
  const context = parseLimit(conn.contextWindow);
  const capabilities = capabilitiesToSend(conn.capabilities);
  return {
    ...(typeof output === "number" ? { max_output_tokens: output } : {}),
    ...(typeof context === "number" ? { context_window: context } : {}),
    ...(Object.keys(capabilities).length ? { capabilities } : {}),
  };
}

/** Update sends `null` for an emptied field so the stored limit is cleared. */
function limitsForUpdate(conn: Connection): Partial<ProviderInput> {
  const output = parseLimit(conn.maxOutputTokens);
  const context = parseLimit(conn.contextWindow);
  return {
    max_output_tokens: typeof output === "number" ? output : null,
    context_window: typeof context === "number" ? context : null,
    capabilities: capabilitiesToSend(conn.capabilities),
  };
}

/** Create sends the rates that were typed and always the multiplier. */
function pricingForCreate(conn: Connection): Partial<ProviderInput> {
  const input = conn.inputCredits.trim();
  const output = conn.outputCredits.trim();
  return {
    ...(input ? { input_credits_per_1k: input } : {}),
    ...(output ? { output_credits_per_1k: output } : {}),
    credit_multiplier: conn.creditMultiplier.trim(),
  };
}

/** Update sends `null` for an emptied rate so the stored rate is cleared. Decimals stay strings. */
function pricingForUpdate(conn: Connection): Partial<ProviderInput> {
  return {
    input_credits_per_1k: conn.inputCredits.trim() || null,
    output_credits_per_1k: conn.outputCredits.trim() || null,
    credit_multiplier: conn.creditMultiplier.trim(),
  };
}

/** The key stays in this component's state only. Closing the dialog unmounts it. */
export function ProviderDialog({
  provider,
  onClose,
}: {
  provider?: Provider;
  onClose: () => void;
}) {
  return provider ? (
    <EditProviderDialog provider={provider} onClose={onClose} />
  ) : (
    <AddProviderDialog onClose={onClose} />
  );
}

// ---- Add: three guided steps ---------------------------------------------------------

const EMPTY_CONNECTION: Connection = {
  code: "",
  label: "",
  endpoint: "",
  deployment: "",
  apiVersion: "",
  wireApi: "chat_completions",
  maxOutputTokens: "",
  contextWindow: "",
  capabilities: {},
  inputCredits: "",
  outputCredits: "",
  creditMultiplier: "1",
  apiKey: "",
};

function AddProviderDialog({ onClose }: { onClose: () => void }) {
  const phone = useBreakpoint() === "phone";
  const buttonSize = phone ? "lg" : "md";
  const presets = useAiPresets();
  const existing = useProviders();
  const { create } = useProviderMutations();
  const [step, setStep] = useState(0);
  const [preset, setPreset] = useState<Preset | null>(null);
  const [conn, setConn] = useState<Connection>(EMPTY_CONNECTION);
  const [selected, setSelected] = useState<string[]>([]);
  const [triedConnect, setTriedConnect] = useState(false);
  const [triedSave, setTriedSave] = useState(false);
  const formId = useId();
  const formRef = useRef<HTMLFormElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const firstRender = useRef(true);

  const shape = preset ? shapeFromPreset(preset) : null;
  const { discover, discovery } = useDiscovery(
    shape ?? {
      kind: "openai",
      endpoint: "",
      endpointHint: null,
      endpointRequired: false,
      wireApi: "chat_completions",
      wireChoices: ["chat_completions"],
      keyMode: "optional",
      supportsDiscovery: false,
    },
  );

  // Each step change moves focus to its heading, so a screen reader announces where it is.
  useEffect(() => {
    if (firstRender.current) {
      firstRender.current = false;
      return;
    }
    headingRef.current?.focus();
  }, [step]);

  const patch = (change: Partial<Connection>) => setConn((current) => ({ ...current, ...change }));
  const errors: ConnectionErrors =
    triedConnect && shape
      ? validateConnection(shape, conn, { isEdit: false, keyStored: false })
      : {};

  const choose = (next: Preset) => {
    if (next.id !== preset?.id) {
      // A different provider starts from its own defaults. The key and the chosen models
      // belong to the old one and must not follow the admin to another host.
      setPreset(next);
      setConn({
        ...EMPTY_CONNECTION,
        code: uniqueCode(
          next.suggested_code,
          (existing.data?.items ?? []).map((item) => item.code),
        ),
        label: next.label,
        endpoint: next.endpoint ?? "",
        wireApi: next.wire_api,
      });
      setSelected([]);
      setTriedConnect(false);
      setTriedSave(false);
      discover.reset();
    }
    setStep(1);
  };

  const input = shape ? discoverInput(shape, conn) : null;
  const fingerprint = (value: DiscoverModelsInput | null | undefined) =>
    JSON.stringify(value ?? null);
  const canReuse = discover.isSuccess && fingerprint(discover.variables) === fingerprint(input);

  const submitConnect = (event?: FormEvent) => {
    event?.preventDefault();
    if (!shape || !input) return;
    setTriedConnect(true);
    if (Object.keys(validateConnection(shape, conn, { isEdit: false, keyStored: false })).length) {
      focusFirstInvalid(formRef.current);
      return;
    }
    if (shape.supportsDiscovery && !canReuse) discover.mutate(input);
    setStep(2);
  };
  const skipDiscovery = () => {
    if (!shape) return;
    setTriedConnect(true);
    if (Object.keys(validateConnection(shape, conn, { isEdit: false, keyStored: false })).length) {
      focusFirstInvalid(formRef.current);
      return;
    }
    setStep(2);
  };

  const modelsError =
    triedSave && shape && modelsRequired(shape.kind) && selected.length === 0
      ? MODELS_REQUIRED_MESSAGE
      : null;

  const save = (event?: FormEvent) => {
    event?.preventDefault();
    if (!preset || !shape || create.isPending) return;
    setTriedSave(true);
    if (modelsRequired(shape.kind) && selected.length === 0) return;
    const endpoint = conn.endpoint.trim();
    const deployment = conn.deployment.trim();
    const apiVersion = conn.apiVersion.trim();
    const body: ProviderInput = {
      code: conn.code.trim(),
      kind: shape.kind,
      label: conn.label.trim(),
      model_ids: selected,
      preset: preset.id,
      ...(shape.kind === "mock" ? {} : { wire_api: conn.wireApi }),
      ...(shape.kind === "mock" ? {} : limitsForCreate(conn)),
      ...(shape.kind === "mock" ? {} : pricingForCreate(conn)),
      ...(endpoint ? { endpoint } : {}),
      ...(shape.kind === "azure_openai" && deployment ? { deployment } : {}),
      ...(shape.kind === "azure_openai" && apiVersion ? { api_version: apiVersion } : {}),
      ...(shape.keyMode !== "none" && conn.apiKey ? { api_key: conn.apiKey } : {}),
    };
    create.mutate(body, { onSuccess: onClose });
  };

  const close = () => {
    if (!create.isPending) onClose();
  };

  let body: ReactNode;
  let footerEnd: ReactNode = null;
  let heading = "Choose a provider";
  if (step === 0 || !preset || !shape) {
    body = (
      <PresetPicker
        presets={presets.data}
        isPending={presets.isPending}
        error={presets.error}
        onRetry={() => void presets.refetch()}
        selectedId={preset?.id}
        onSelect={choose}
      />
    );
  } else if (step === 1) {
    heading = "Connect";
    body = (
      <form id={formId} ref={formRef} onSubmit={submitConnect} noValidate>
        <VStack gap={4}>
          <Text type="supporting">
            Setting up {preset.label}.{" "}
            {preset.docs_url.startsWith("https://") ? (
              <a href={preset.docs_url} target="_blank" rel="noreferrer noopener">
                Provider docs
              </a>
            ) : null}
          </Text>
          <ConnectionFields shape={shape} value={conn} onChange={patch} errors={errors} showCode />
          {shape.supportsDiscovery ? (
            <div>
              <Button
                label="Enter models manually"
                variant="ghost"
                size={buttonSize}
                onClick={skipDiscovery}
              />
            </div>
          ) : null}
        </VStack>
      </form>
    );
    footerEnd = (
      <>
        <Button label="Back" variant="secondary" size={buttonSize} onClick={() => setStep(0)} />
        <Button
          label={shape.supportsDiscovery && !canReuse ? "Fetch models" : "Next"}
          variant="primary"
          size={buttonSize}
          type="submit"
          form={formId}
        />
      </>
    );
  } else {
    heading = "Choose models";
    body = (
      <form id={formId} onSubmit={save} noValidate>
        <VStack gap={4}>
          <ModelPicker
            providerLabel={preset.label}
            discovery={discovery}
            selected={selected}
            onSelectedChange={setSelected}
            onFetch={() => input && discover.mutate(input)}
            fetchLabel="Fetch models"
            error={modelsError}
          />
          {create.error ? <ErrorNotice error={create.error} /> : null}
        </VStack>
      </form>
    );
    footerEnd = (
      <>
        <Button
          label="Back"
          variant="secondary"
          size={buttonSize}
          isDisabled={create.isPending}
          onClick={() => setStep(1)}
        />
        <Button
          label="Add provider"
          variant="primary"
          size={buttonSize}
          type="submit"
          form={formId}
          isLoading={create.isPending}
        />
      </>
    );
  }

  return (
    <ResponsiveDialog
      title="Add AI provider"
      width={560}
      onClose={close}
      footer={
        <HStack gap={2} hAlign="between">
          <Button
            label="Cancel"
            variant="ghost"
            size={buttonSize}
            onClick={close}
            isDisabled={create.isPending}
          />
          <HStack gap={2}>{footerEnd}</HStack>
        </HStack>
      }
    >
      <VStack gap={4}>
        <WizardProgress step={step} />
        <div key={step} className="wizard-step">
          <VStack gap={4}>
            {/* Not SectionTitle: this heading takes focus on each step change. */}
            <div className="section-title">
              <IconChip icon={STEP_ICONS[step] ?? Sparkles} size="sm" />
              <Heading level={3} ref={headingRef} tabIndex={-1} className="wizard-heading">
                {heading}
              </Heading>
            </div>
            {body}
          </VStack>
        </div>
      </VStack>
    </ResponsiveDialog>
  );
}

// ---- Edit: one form, with models refreshed on demand ----------------------------------

function EditProviderDialog({ provider, onClose }: { provider: Provider; onClose: () => void }) {
  const presets = useAiPresets();
  const { update } = useProviderMutations();
  const preset = presets.data?.find((item) => item.id === provider.preset);
  const shape = shapeFromProvider(provider, preset);
  const [conn, setConn] = useState<Connection>({
    code: provider.code,
    label: provider.label,
    endpoint: provider.endpoint ?? "",
    deployment: provider.deployment ?? "",
    apiVersion: provider.api_version ?? "",
    wireApi: shape.wireApi,
    maxOutputTokens: provider.max_output_tokens ? String(provider.max_output_tokens) : "",
    contextWindow: provider.context_window ? String(provider.context_window) : "",
    capabilities: provider.capabilities ?? {},
    inputCredits: provider.input_credits_per_1k ? trimDecimal(provider.input_credits_per_1k) : "",
    outputCredits: provider.output_credits_per_1k
      ? trimDecimal(provider.output_credits_per_1k)
      : "",
    creditMultiplier: provider.credit_multiplier ? trimDecimal(provider.credit_multiplier) : "1",
    apiKey: "",
  });
  const [selected, setSelected] = useState<string[]>(provider.model_ids);
  const [replacing, setReplacing] = useState(false);
  const [submitted, setSubmitted] = useState(false);
  const { discover, discovery } = useDiscovery(shape);

  const keyStored = provider.has_secret;
  const patch = (change: Partial<Connection>) => setConn((current) => ({ ...current, ...change }));
  const errors = submitted ? validateConnection(shape, conn, { isEdit: true, keyStored }) : {};
  const modelsError =
    submitted && modelsRequired(shape.kind) && selected.length === 0
      ? MODELS_REQUIRED_MESSAGE
      : null;

  // The stored key is reused on the server through provider_id, so it is never re-entered.
  // A replacement key typed in this dialog takes precedence.
  const refresh = () =>
    discover.mutate(discoverInput(shape, conn, keyStored ? provider.id : undefined));

  const submit = () => {
    setSubmitted(true);
    if (Object.keys(validateConnection(shape, conn, { isEdit: true, keyStored })).length) return;
    if (modelsRequired(shape.kind) && selected.length === 0) return;
    const endpoint = conn.endpoint.trim();
    const deployment = conn.deployment.trim();
    const apiVersion = conn.apiVersion.trim();
    const body: ProviderInput = {
      label: conn.label.trim(),
      model_ids: selected,
      ...(shape.kind === "mock" ? {} : { wire_api: conn.wireApi }),
      ...(shape.kind === "mock" ? {} : limitsForUpdate(conn)),
      ...(shape.kind === "mock" ? {} : pricingForUpdate(conn)),
      ...(endpoint ? { endpoint } : provider.endpoint ? { endpoint: null } : {}),
      ...(deployment ? { deployment } : provider.deployment ? { deployment: null } : {}),
      ...(apiVersion
        ? { api_version: apiVersion }
        : provider.api_version
          ? { api_version: null }
          : {}),
      ...(replacing && conn.apiKey ? { api_key: conn.apiKey } : {}),
    };
    update.mutate({ id: provider.id, ...body }, { onSuccess: onClose });
  };

  return (
    <FormDialog
      title="Edit AI provider"
      subtitle={`${provider.code} · ${KIND_LABEL[provider.kind] ?? provider.kind}`}
      submitLabel="Save changes"
      isPending={update.isPending}
      error={update.error}
      onClose={onClose}
      onSubmit={submit}
    >
      <ConnectionFields
        shape={shape}
        value={conn}
        onChange={patch}
        errors={errors}
        showCode={false}
        storedKey={
          keyStored
            ? { hint: provider.secret_hint, replacing, onReplace: () => setReplacing(true) }
            : undefined
        }
      />
      <VStack gap={3}>
        <SectionTitle icon={Boxes} level={3}>
          Models
        </SectionTitle>
        <ModelPicker
          providerLabel={preset?.label ?? KIND_LABEL[provider.kind]}
          discovery={discovery}
          selected={selected}
          onSelectedChange={setSelected}
          onFetch={refresh}
          fetchLabel="Refresh models"
          error={modelsError}
        />
      </VStack>
    </FormDialog>
  );
}
