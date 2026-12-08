import { type KeyboardEvent, useId, useMemo, useRef, useState } from "react";

import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import { Skeleton } from "@astryxdesign/core/Skeleton";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { TextInput } from "@astryxdesign/core/TextInput";
import { VisuallyHidden } from "@astryxdesign/core/VisuallyHidden";
import { Check, HardDrive, LockOpen, type LucideIcon, SearchX, WifiOff, Zap } from "lucide-react";

import { EmptyBlock, ErrorNotice } from "@/components/Feedback";
import type { Preset } from "@/lib/types";

import { matchesPreset, monogram, presetBadges } from "./presets";

/** A picture for each fact `presetBadges` states. */
const BADGE_ICONS: Record<string, LucideIcon> = {
  "Responses API": Zap,
  "No network": WifiOff,
  "No key needed": LockOpen,
  Local: HardDrive,
};

function FactBadge({ label }: { label: string }) {
  const Icon = BADGE_ICONS[label];
  return (
    <Badge variant="neutral" label={label} icon={Icon ? <Icon aria-hidden="true" /> : undefined} />
  );
}

interface PresetPickerProps {
  presets: Preset[] | undefined;
  isPending: boolean;
  error: unknown;
  onRetry: () => void;
  /** The preset chosen earlier, marked when the admin comes back to this step. */
  selectedId?: string;
  onSelect: (preset: Preset) => void;
}

/**
 * Searchable list of presets. The list is one Tab stop (roving tabindex): Arrow keys, Home
 * and End move between rows, Enter or Space picks one. ArrowDown from the search box lands
 * on the first row and ArrowUp from the first row returns to it.
 */
export function PresetPicker({
  presets,
  isPending,
  error,
  onRetry,
  selectedId,
  onSelect,
}: PresetPickerProps) {
  const [query, setQuery] = useState("");
  const [activeId, setActiveId] = useState<string | undefined>(selectedId);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const resultsId = useId();
  const visible = useMemo(
    () => (presets ?? []).filter((preset) => matchesPreset(preset, query)),
    [presets, query],
  );
  // The roving stop falls back to the first row when the active one is filtered out.
  const stopId = visible.some((preset) => preset.id === activeId) ? activeId : visible[0]?.id;

  const focusRow = (id: string | undefined) => {
    if (!id) return;
    setActiveId(id);
    const row = listRef.current?.querySelector<HTMLElement>(`[data-preset="${CSS.escape(id)}"]`);
    row?.focus();
  };

  const onRowKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    const last = visible.length - 1;
    let target: number | null = null;
    switch (event.key) {
      case "ArrowDown":
      case "ArrowRight":
        target = Math.min(index + 1, last);
        break;
      case "ArrowUp":
      case "ArrowLeft":
        if (index === 0) {
          event.preventDefault();
          searchRef.current?.focus();
          return;
        }
        target = index - 1;
        break;
      case "Home":
        target = 0;
        break;
      case "End":
        target = last;
        break;
      default:
        return;
    }
    event.preventDefault();
    focusRow(visible[target]?.id);
  };

  let body;
  if (isPending) {
    body = (
      <VStack gap={3} role="status" aria-busy="true" aria-label="Loading providers">
        {Array.from({ length: 5 }, (_, index) => (
          <HStack key={index} gap={3} vAlign="center">
            <Skeleton height="var(--icon-tile)" width="var(--icon-tile)" index={index} />
            <VStack gap={1} className="preset-text">
              <Skeleton height="var(--spacing-4)" width="45%" index={index} />
              <Skeleton height="var(--spacing-3)" width="80%" index={index} />
            </VStack>
          </HStack>
        ))}
      </VStack>
    );
  } else if (error || !presets) {
    body = <ErrorNotice error={error} title="Could not load the provider list" onRetry={onRetry} />;
  } else if (visible.length === 0) {
    body = (
      <EmptyBlock
        title={`No provider matches "${query.trim()}".`}
        description='Try another name, or choose "Custom (OpenAI-compatible)".'
        icon={<SearchX aria-hidden="true" />}
        action={
          <Button
            label="Clear search"
            variant="secondary"
            onClick={() => {
              setQuery("");
              searchRef.current?.focus();
            }}
          />
        }
      />
    );
  } else {
    body = (
      <ul className="preset-list" ref={listRef} aria-label="Providers">
        {visible.map((preset, index) => {
          const badges = presetBadges(preset);
          const selected = preset.id === selectedId;
          return (
            <li key={preset.id}>
              <button
                type="button"
                className="preset-row"
                data-preset={preset.id}
                tabIndex={preset.id === stopId ? 0 : -1}
                aria-current={selected ? "true" : undefined}
                onClick={() => onSelect(preset)}
                onFocus={() => setActiveId(preset.id)}
                onKeyDown={(event) => onRowKeyDown(event, index)}
              >
                <span className="monogram" aria-hidden="true">
                  {monogram(preset.label)}
                </span>
                <span className="preset-text">
                  <Text weight="medium">{preset.label}</Text>
                  <Text type="supporting">{preset.description}</Text>
                  {badges.length > 0 ? (
                    <HStack gap={1} wrap="wrap" className="preset-badges">
                      {badges.map((badge) => (
                        <FactBadge key={badge} label={badge} />
                      ))}
                    </HStack>
                  ) : null}
                </span>
                {selected ? (
                  <Check size={20} strokeWidth={1.5} aria-label="Selected" role="img" />
                ) : null}
              </button>
            </li>
          );
        })}
      </ul>
    );
  }

  return (
    <VStack gap={3}>
      <TextInput
        ref={searchRef}
        label="Search providers"
        isLabelHidden
        type="search"
        placeholder="Search providers"
        value={query}
        onChange={setQuery}
        hasSpellCheck={false}
        autoCapitalize="off"
        aria-controls={resultsId}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" && visible.length > 0) {
            event.preventDefault();
            focusRow(stopId);
          }
        }}
      />
      <div id={resultsId}>{body}</div>
      <VisuallyHidden as="div" role="status">
        {presets && !isPending ? `${visible.length} providers shown` : ""}
      </VisuallyHidden>
    </VStack>
  );
}
