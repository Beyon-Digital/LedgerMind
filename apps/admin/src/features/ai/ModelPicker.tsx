import { type KeyboardEvent, useDeferredValue, useId, useMemo, useState } from "react";

import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { CheckboxInput } from "@astryxdesign/core/CheckboxInput";
import { Skeleton } from "@astryxdesign/core/Skeleton";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { TextInput } from "@astryxdesign/core/TextInput";
import { Token } from "@astryxdesign/core/Token";
import { VisuallyHidden } from "@astryxdesign/core/VisuallyHidden";

import { ErrorNotice } from "@/components/Feedback";
import { useTouchSize } from "@/lib/breakpoint";
import type { DiscoveredModel } from "@/lib/types";

/** Rows rendered at once. A longer match list is cut here and the admin narrows it by search. */
export const MODEL_ROW_LIMIT = 100;
/** Chips rendered before the rest collapse into "and N more". */
export const CHIP_LIMIT = 30;
const MODEL_ID_MAX = 200;

export type Discovery =
  | { status: "idle" }
  /** The provider has no model list, so manual entry is the only way. */
  | { status: "unsupported" }
  | { status: "pending" }
  | { status: "error"; error: unknown }
  | { status: "success"; models: DiscoveredModel[]; host: string; truncated: boolean };

interface ModelPickerProps {
  /** The provider's name, for the notice shown when it has no model list. */
  providerLabel: string;
  discovery: Discovery;
  selected: string[];
  onSelectedChange: (ids: string[]) => void;
  /** Runs discovery (first fetch, refresh or retry). */
  onFetch: () => void;
  /** Label of the fetch action while nothing has been fetched. */
  fetchLabel: string;
  /** Shown under the manual input, for example "Add at least one model ID". */
  error?: string | null;
}

/** Split pasted text on commas, spaces and new lines. */
export function parseModelIds(text: string): string[] {
  return text
    .split(/[\s,]+/)
    .map((item) => item.trim())
    .filter(Boolean);
}

export function modelIdProblem(id: string): string | null {
  if (id.length > MODEL_ID_MAX) return `A model ID is at most ${MODEL_ID_MAX} characters.`;
  return null;
}

function matches(model: DiscoveredModel, needle: string): boolean {
  return (
    model.id.toLowerCase().includes(needle) ||
    model.label.toLowerCase().includes(needle) ||
    (model.owned_by ?? "").toLowerCase().includes(needle)
  );
}

/**
 * Searchable checklist of discovered models with manual entry as the fallback. Typing
 * stays responsive for a 1000-model list because at most MODEL_ROW_LIMIT rows are rendered
 * and the filter runs on a deferred value.
 */
export function ModelPicker({
  providerLabel,
  discovery,
  selected,
  onSelectedChange,
  onFetch,
  fetchLabel,
  error,
}: ModelPickerProps) {
  const touch = useTouchSize();
  const [query, setQuery] = useState("");
  const deferred = useDeferredValue(query);
  const [manual, setManual] = useState("");
  const [manualProblem, setManualProblem] = useState<string | null>(null);
  const listId = useId();
  const selectedSet = useMemo(() => new Set(selected), [selected]);
  const models = discovery.status === "success" ? discovery.models : null;

  const { shown, matchCount } = useMemo(() => {
    if (!models) return { shown: [] as DiscoveredModel[], matchCount: 0 };
    const needle = deferred.trim().toLowerCase();
    const all = needle ? models.filter((model) => matches(model, needle)) : models;
    return { shown: all.slice(0, MODEL_ROW_LIMIT), matchCount: all.length };
  }, [models, deferred]);

  const knownIds = useMemo(() => new Set(models?.map((model) => model.id)), [models]);
  // Only meaningful when the whole list was returned; a truncated list may omit real models.
  const unlisted =
    discovery.status === "success" && !discovery.truncated
      ? selected.filter((id) => !knownIds.has(id))
      : [];

  const toggle = (id: string, checked: boolean) =>
    onSelectedChange(checked ? [...selected, id] : selected.filter((item) => item !== id));
  const selectShown = () => {
    const next = [...selected];
    for (const model of shown) if (!selectedSet.has(model.id)) next.push(model.id);
    onSelectedChange(next);
  };

  const addManual = () => {
    const ids = parseModelIds(manual);
    if (ids.length === 0) {
      setManualProblem("Enter a model ID.");
      return;
    }
    const problem = ids.map(modelIdProblem).find(Boolean) ?? null;
    if (problem) {
      setManualProblem(problem);
      return;
    }
    const next = [...selected];
    for (const id of ids) if (!next.includes(id)) next.push(id);
    onSelectedChange(next);
    setManual("");
    setManualProblem(null);
  };
  const onManualKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key !== "Enter") return;
    // Enter adds the ID; it must not submit the step's form.
    event.preventDefault();
    addManual();
  };

  const stale =
    discovery.status === "success" && discovery.truncated
      ? `Only the first ${discovery.models.length} models are listed. Search, or add an ID by hand for any other.`
      : null;

  let status;
  switch (discovery.status) {
    case "pending":
      status = (
        <VStack gap={2} role="status" aria-busy="true" aria-label="Fetching models">
          <Text type="supporting">Fetching models...</Text>
          {Array.from({ length: 5 }, (_, index) => (
            <Skeleton key={index} height="var(--touch-target)" width="100%" index={index} />
          ))}
        </VStack>
      );
      break;
    case "error":
      status = (
        <VStack gap={2}>
          <ErrorNotice error={discovery.error} title="Could not fetch models" onRetry={onFetch} />
          <Text type="supporting">
            Your details are kept. You can go back to change them, or add model IDs by hand below.
          </Text>
        </VStack>
      );
      break;
    case "unsupported":
      status = (
        <VStack gap={1}>
          <Text weight="medium">{`${providerLabel} has no model list to fetch`}</Text>
          <Text type="supporting">Add the model IDs by hand below.</Text>
        </VStack>
      );
      break;
    case "idle":
      status = (
        <HStack gap={3} vAlign="center" wrap="wrap">
          <Text type="supporting">No models fetched yet.</Text>
          <Button label={fetchLabel} variant="secondary" size={touch} onClick={onFetch} />
        </HStack>
      );
      break;
    case "success":
      status = (
        <VStack gap={3}>
          <HStack gap={3} vAlign="center" hAlign="between" wrap="wrap">
            <Text type="supporting">
              {discovery.models.length} models from {discovery.host}
            </Text>
            <Button label="Refresh models" variant="ghost" size={touch} onClick={onFetch} />
          </HStack>
          {discovery.models.length === 0 ? (
            <Text type="supporting">The provider returned no models. Add an ID by hand below.</Text>
          ) : (
            <>
              <TextInput
                label="Search models"
                isLabelHidden
                type="search"
                placeholder="Search models"
                value={query}
                onChange={setQuery}
                hasSpellCheck={false}
                autoCapitalize="off"
                aria-controls={listId}
              />
              <HStack gap={2} vAlign="center" wrap="wrap">
                <Button
                  label="Select all shown"
                  variant="secondary"
                  size={touch}
                  isDisabled={shown.length === 0}
                  onClick={selectShown}
                />
                <Button
                  label="Clear"
                  variant="ghost"
                  size={touch}
                  isDisabled={selected.length === 0}
                  onClick={() => onSelectedChange([])}
                />
                <Text type="supporting" role="status">
                  {selected.length} selected
                </Text>
              </HStack>
              <div id={listId} className="model-list" role="group" aria-label="Discovered models">
                {shown.length === 0 ? (
                  <Text type="supporting" className="model-empty">
                    {`No model matches "${deferred.trim()}".`}
                  </Text>
                ) : (
                  shown.map((model) => (
                    <div key={model.id} className="model-row">
                      <CheckboxInput
                        label={model.id}
                        description={model.label !== model.id ? model.label : undefined}
                        value={selectedSet.has(model.id)}
                        onChange={(checked) => toggle(model.id, checked)}
                      />
                    </div>
                  ))
                )}
              </div>
              <VisuallyHidden as="div" role="status">
                {`${matchCount} models match`}
              </VisuallyHidden>
              {matchCount > shown.length ? (
                <Text type="supporting">
                  Showing the first {shown.length} of {matchCount} matches. Search to narrow the
                  list.
                </Text>
              ) : null}
            </>
          )}
          {stale ? <Text type="supporting">{stale}</Text> : null}
        </VStack>
      );
      break;
  }

  return (
    <VStack gap={4}>
      {status}
      {selected.length > 0 ? (
        <VStack gap={2}>
          <Text type="label">Selected models ({selected.length})</Text>
          <HStack gap={2} wrap="wrap" role="list" aria-label="Selected models">
            {selected.slice(0, CHIP_LIMIT).map((id) => (
              <span role="listitem" key={id}>
                <Token
                  label={id}
                  size="md"
                  onRemove={() => onSelectedChange(selected.filter((item) => item !== id))}
                />
              </span>
            ))}
            {selected.length > CHIP_LIMIT ? (
              <Text type="supporting">and {selected.length - CHIP_LIMIT} more</Text>
            ) : null}
          </HStack>
        </VStack>
      ) : null}
      {unlisted.length > 0 ? (
        <Banner
          status="warning"
          title={`Not in provider list: ${unlisted.length === 1 ? "1 model" : `${unlisted.length} models`}`}
          description={`${unlisted.slice(0, 5).join(", ")}${unlisted.length > 5 ? ", ..." : ""}. They may have been retired, or the ID may have a typo.`}
          collapsible={false}
        />
      ) : null}
      <HStack gap={2} vAlign="end">
        <div className="grow">
          <TextInput
            label="Add a model ID manually"
            description="For a model the list does not show. Separate several with commas."
            value={manual}
            onChange={(value) => {
              setManual(value);
              if (manualProblem) setManualProblem(null);
            }}
            onKeyDown={onManualKey}
            hasSpellCheck={false}
            autoCapitalize="off"
            status={manualProblem ? { type: "error", message: manualProblem } : undefined}
            statusVariant="detached"
          />
        </div>
        <div className="no-shrink">
          <Button label="Add" variant="secondary" size={touch} onClick={addManual} />
        </div>
      </HStack>
      {error ? (
        <Text type="supporting" className="field-error" role="alert">
          {error}
        </Text>
      ) : null}
    </VStack>
  );
}
