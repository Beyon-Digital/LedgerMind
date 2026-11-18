import { useState } from "react";

import { BottomSheet } from "@astryxdesign/core/BottomSheet";
import { Button } from "@astryxdesign/core/Button";
import { Heading } from "@astryxdesign/core/Heading";
import { Selector } from "@astryxdesign/core/Selector";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { TextInput } from "@astryxdesign/core/TextInput";
import { Token } from "@astryxdesign/core/Token";

import { useBreakpoint } from "@/lib/breakpoint";

export interface FilterField {
  id: string;
  label: string;
  kind: "select" | "text";
  value: string;
  onChange: (value: string) => void;
  options?: { value: string; label: string }[];
  placeholder?: string;
  /** The value that means "no filter". Defaults to the empty string. */
  neutral?: string;
}

interface FilterBarProps {
  search?: {
    label: string;
    value: string;
    onChange: (value: string) => void;
    placeholder?: string;
  };
  fields: FilterField[];
  onClear: () => void;
}

function describe(field: FilterField): string {
  const option = field.options?.find((candidate) => candidate.value === field.value);
  return `${field.label}: ${option?.label ?? field.value}`;
}

function FieldControl({ field, size }: { field: FilterField; size: "md" | "lg" }) {
  return field.kind === "select" ? (
    <Selector
      label={field.label}
      value={field.value}
      onChange={field.onChange}
      options={field.options ?? []}
      presentation="adaptive"
      size={size}
      containerClassName="filter-field"
    />
  ) : (
    <TextInput
      label={field.label}
      value={field.value}
      onChange={field.onChange}
      placeholder={field.placeholder}
      hasClear
      size={size}
      containerClassName="filter-field"
    />
  );
}

/**
 * Search and filters. Inline on tablet and desktop. On phones the search box stays visible,
 * every other filter moves into one bottom sheet, and applied filters show as removable chips.
 */
export function FilterBar({ search, fields, onClear }: FilterBarProps) {
  const phone = useBreakpoint() === "phone";
  const [open, setOpen] = useState(false);
  const applied = fields.filter((field) => field.value !== (field.neutral ?? ""));

  if (!phone) {
    return (
      <HStack gap={3} wrap="wrap" vAlign="end">
        {search ? (
          <TextInput
            label={search.label}
            type="search"
            value={search.value}
            onChange={search.onChange}
            placeholder={search.placeholder}
            hasClear
            containerClassName="filter-field"
          />
        ) : null}
        {fields.map((field) => (
          <FieldControl key={field.id} field={field} size="md" />
        ))}
      </HStack>
    );
  }

  return (
    <VStack gap={3}>
      <HStack gap={2} vAlign="end">
        {search ? (
          <TextInput
            label={search.label}
            isLabelHidden
            type="search"
            value={search.value}
            onChange={search.onChange}
            placeholder={search.label}
            hasClear
            size="lg"
            containerClassName="grow"
          />
        ) : null}
        {fields.length > 0 ? (
          <Button
            label={applied.length > 0 ? `Filters (${applied.length})` : "Filters"}
            variant="secondary"
            size="lg"
            className="no-shrink"
            onClick={() => setOpen(true)}
          />
        ) : null}
      </HStack>
      {applied.length > 0 ? (
        <HStack gap={2} wrap="wrap" aria-label="Applied filters" role="list">
          {applied.map((field) => (
            <span key={field.id} role="listitem">
              <Token label={describe(field)} onRemove={() => field.onChange(field.neutral ?? "")} />
            </span>
          ))}
        </HStack>
      ) : null}
      {/* Always mounted so the sheet can play its exit and return focus to "Filters". */}
      <BottomSheet
        isOpen={open}
        onOpenChange={setOpen}
        label="Filters"
        purpose="form"
        height="capped"
      >
        <div className="sheet-body">
          <Heading level={2}>Filters</Heading>
          <div className="sheet-content">
            <VStack gap={4}>
              {fields.map((field) => (
                <FieldControl key={field.id} field={field} size="lg" />
              ))}
            </VStack>
          </div>
          <div className="sheet-footer">
            <HStack gap={2} hAlign="end">
              <Button label="Clear all" variant="secondary" size="lg" onClick={onClear} />
              <Button label="Done" variant="primary" size="lg" onClick={() => setOpen(false)} />
            </HStack>
          </div>
        </div>
      </BottomSheet>
    </VStack>
  );
}
