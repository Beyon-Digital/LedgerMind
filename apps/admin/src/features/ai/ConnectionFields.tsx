import { useId } from "react";

import { Button } from "@astryxdesign/core/Button";
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { TextInput } from "@astryxdesign/core/TextInput";

import { useTouchSize } from "@/lib/breakpoint";
import type { WireApi } from "@/lib/types";

import { deploymentProblem, endpointProblem } from "./provider-rules";
import type { ProviderShape } from "./presets";

/** Everything typed on the Connect step, kept in the dialog so Back and Next lose nothing. */
export interface Connection {
  code: string;
  label: string;
  endpoint: string;
  deployment: string;
  apiVersion: string;
  wireApi: WireApi;
  /** Write-only. Lives in component state only and dies with the dialog. */
  apiKey: string;
}

export interface ConnectionErrors {
  code?: string;
  label?: string;
  endpoint?: string;
  deployment?: string;
  apiKey?: string;
}

interface ValidateOptions {
  /** Editing: the code is fixed and a stored key counts as present. */
  isEdit: boolean;
  keyStored: boolean;
}

/** Mirrors the server's rules so a mistake is caught before the request. */
export function validateConnection(
  shape: ProviderShape,
  value: Connection,
  { isEdit, keyStored }: ValidateOptions,
): ConnectionErrors {
  const errors: ConnectionErrors = {};
  if (!isEdit && !/^\S+$/.test(value.code.trim())) errors.code = "Enter a code without spaces.";
  if (!value.label.trim()) errors.label = "Enter a label.";
  const endpoint = endpointProblem(shape.kind, value.endpoint, shape.endpointRequired);
  if (endpoint) errors.endpoint = endpoint;
  if (shape.kind === "azure_openai") {
    const deployment = deploymentProblem(value.deployment);
    if (deployment) errors.deployment = deployment;
  }
  if (shape.kind !== "mock" && shape.keyMode === "required" && !keyStored && !value.apiKey) {
    errors.apiKey = "Enter the API key.";
  }
  return errors;
}

interface ConnectionFieldsProps {
  shape: ProviderShape;
  value: Connection;
  onChange: (patch: Partial<Connection>) => void;
  /** Present only after a failed attempt to continue. */
  errors: ConnectionErrors;
  showCode: boolean;
  /** Edit mode, when a key is already stored. */
  storedKey?: { hint: string | null; replacing: boolean; onReplace: () => void };
  isDisabled?: boolean;
}

const STYLE_LABEL: Record<WireApi, string> = {
  responses: "Responses",
  chat_completions: "Chat Completions",
  anthropic_messages: "Anthropic Messages",
};
/** The fields shared by the Add wizard's Connect step and the Edit form. */
export function ConnectionFields({
  shape,
  value,
  onChange,
  errors,
  showCode,
  storedKey,
  isDisabled = false,
}: ConnectionFieldsProps) {
  const touch = useTouchSize();
  const styleHelpId = useId();
  const { kind } = shape;
  const showEndpoint = kind !== "mock";
  const showStyle = kind !== "mock" && shape.wireChoices.length > 1;
  const keyVisible =
    kind !== "mock" && shape.keyMode !== "none" && (!storedKey || storedKey.replacing);
  const keyRequired = shape.keyMode === "required";
  const err = (message: string | undefined) =>
    message ? ({ type: "error", message } as const) : undefined;

  const endpointDescription =
    shape.endpoint && !shape.endpointRequired
      ? undefined
      : shape.endpointHint
        ? `Base URL, for example ${shape.endpointHint}.`
        : kind === "azure_openai"
          ? "OpenAI-compatible base URL, for example https://my-resource.openai.azure.com/openai/v1."
          : shape.endpointRequired
            ? "Base URL of the OpenAI-compatible API, for example https://llm.example.com/v1."
            : "Leave empty to use the default endpoint.";

  return (
    <VStack gap={4}>
      <TextInput
        label="Label"
        value={value.label}
        onChange={(label) => onChange({ label })}
        isRequired
        isDisabled={isDisabled}
        status={err(errors.label)}
        statusVariant="detached"
      />
      {showEndpoint ? (
        <TextInput
          label="Endpoint"
          type="url"
          description={endpointDescription}
          value={value.endpoint}
          onChange={(endpoint) => onChange({ endpoint })}
          isRequired={shape.endpointRequired}
          isOptional={!shape.endpointRequired}
          isDisabled={isDisabled}
          hasSpellCheck={false}
          autoCapitalize="off"
          status={err(errors.endpoint)}
          statusVariant="detached"
        />
      ) : null}
      {kind === "azure_openai" ? (
        <>
          <TextInput
            label="Deployment"
            description="The deployment name from your Azure resource."
            value={value.deployment}
            onChange={(deployment) => onChange({ deployment })}
            isRequired
            isDisabled={isDisabled}
            hasSpellCheck={false}
            autoCapitalize="off"
            status={err(errors.deployment)}
            statusVariant="detached"
          />
          <TextInput
            label="API version"
            value={value.apiVersion}
            onChange={(apiVersion) => onChange({ apiVersion })}
            isOptional
            isDisabled={isDisabled}
            hasSpellCheck={false}
          />
        </>
      ) : null}
      {showStyle ? (
        <VStack gap={2}>
          <Text type="label" as="label">
            API style
          </Text>
          <SegmentedControl
            label="API style"
            value={value.wireApi}
            onChange={(next) => onChange({ wireApi: next as WireApi })}
            layout="fill"
            size={touch}
            isDisabled={isDisabled}
            aria-describedby={styleHelpId}
          >
            {[...shape.wireChoices]
              .sort((a, b) => (a === "responses" ? -1 : b === "responses" ? 1 : 0))
              .map((choice) => (
                <SegmentedControlItem key={choice} value={choice} label={STYLE_LABEL[choice]} />
              ))}
          </SegmentedControl>
          <Text type="supporting" id={styleHelpId}>
            Responses (recommended) is OpenAI&apos;s newer API. Chat Completions is the older API
            that nearly every provider supports.
          </Text>
        </VStack>
      ) : null}
      {kind === "mock" ? null : storedKey && !storedKey.replacing ? (
        <VStack gap={2}>
          <Text type="label">API key</Text>
          <HStack gap={3} vAlign="center" wrap="wrap">
            <Text type="supporting">
              A key is stored{storedKey.hint ? `, ending in ${storedKey.hint}` : ""}. It is never
              shown.
            </Text>
            <Button
              label="Replace key"
              variant="secondary"
              size="sm"
              onClick={storedKey.onReplace}
            />
          </HStack>
        </VStack>
      ) : keyVisible ? (
        <TextInput
          label={storedKey ? "New API key" : "API key"}
          description={
            storedKey
              ? "Replaces the stored key. Leave blank to keep the current one."
              : "Stored encrypted. It cannot be read back."
          }
          type="password"
          value={value.apiKey}
          onChange={(apiKey) => onChange({ apiKey })}
          autoComplete="new-password"
          hasSpellCheck={false}
          autoCapitalize="off"
          isRequired={keyRequired && !storedKey}
          isOptional={!keyRequired || Boolean(storedKey)}
          isDisabled={isDisabled}
          status={err(errors.apiKey)}
          statusVariant="detached"
        />
      ) : (
        <Text type="supporting">This provider needs no API key.</Text>
      )}
      {showCode ? (
        <TextInput
          label="Code"
          description="Short identifier, for example azure-prod. It cannot be changed."
          value={value.code}
          onChange={(code) => onChange({ code })}
          isRequired
          isDisabled={isDisabled}
          autoCapitalize="off"
          hasSpellCheck={false}
          status={err(errors.code)}
          statusVariant="detached"
        />
      ) : null}
    </VStack>
  );
}
