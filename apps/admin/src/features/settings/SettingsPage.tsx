import { useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { TextInput } from "@astryxdesign/core/TextInput";

import { ErrorNotice } from "@/components/Feedback";
import { FormDialog } from "@/components/FormDialog";
import { PageHeader } from "@/components/PageHeader";
import { useTouchSize } from "@/lib/breakpoint";
import { useSettingMutations, useSettings } from "@/lib/queries";
import type { PlatformSetting } from "@/lib/types";

import { SETTINGS, settingValue, typedValue } from "./settings-form";

function SettingDialog({ setting, onClose }: { setting: PlatformSetting; onClose: () => void }) {
  const spec = SETTINGS[setting.key];
  const { save } = useSettingMutations();
  const [typed, setTyped] = useState<Record<string, string>>(() =>
    Object.fromEntries(
      spec.fields.map((field) => [field.name, typedValue(setting.value?.[field.name])]),
    ),
  );
  const [secret, setSecret] = useState("");

  return (
    <FormDialog
      title={`Edit ${spec.noun}`}
      subtitle="Takes effect on the next request. Empty fields use the server's defaults."
      submitLabel="Save"
      isPending={save.isPending}
      error={save.error}
      onClose={onClose}
      onSubmit={() =>
        save.mutate(
          {
            key: setting.key,
            value: settingValue(spec.fields, typed),
            ...(secret.trim() ? { secret: secret.trim() } : {}),
          },
          { onSuccess: onClose },
        )
      }
    >
      {spec.fields.map((field) => (
        <TextInput
          key={field.name}
          label={field.label}
          description={field.hint}
          value={typed[field.name] ?? ""}
          onChange={(text) => setTyped((now) => ({ ...now, [field.name]: text }))}
          autoCapitalize="off"
          hasSpellCheck={false}
        />
      ))}
      {spec.secret ? (
        <TextInput
          label={spec.secret}
          description={
            setting.has_secret
              ? "Replaces the stored value. Leave blank to keep the current one."
              : "Stored encrypted. It cannot be read back."
          }
          type="password"
          value={secret}
          onChange={setSecret}
          autoComplete="new-password"
          autoCapitalize="off"
          hasSpellCheck={false}
        />
      ) : null}
    </FormDialog>
  );
}

function summary(setting: PlatformSetting): string {
  if (!setting.value) return "From the server environment";
  const spec = SETTINGS[setting.key];
  const parts = spec.fields
    .filter((field) => setting.value?.[field.name] != null)
    .map((field) => `${field.label}: ${typedValue(setting.value?.[field.name])}`);
  if (spec.secret) {
    parts.push(
      setting.has_secret
        ? `${spec.secret}: ends in ${setting.secret_hint ?? "…"}`
        : `${spec.secret}: not stored`,
    );
  }
  return parts.join(" · ") || "Saved with the server's defaults";
}

export function SettingsPage() {
  const query = useSettings();
  const { reset } = useSettingMutations();
  const [editing, setEditing] = useState<PlatformSetting | null>(null);
  const touch = useTouchSize();

  return (
    <VStack gap={6}>
      <PageHeader
        title="Settings"
        description="Keys and limits that change without a redeploy. Secrets can be replaced, never read."
      />
      {query.isError ? (
        <ErrorNotice
          error={query.error}
          title="Could not load settings"
          onRetry={() => void query.refetch()}
        />
      ) : (
        query.data?.items.map((setting) => {
          const spec = SETTINGS[setting.key];
          return (
            <VStack key={setting.key} gap={2}>
              <Text weight="semibold">{spec.title}</Text>
              <Text type="supporting">{spec.about}</Text>
              <Text>{summary(setting)}</Text>
              <HStack gap={2}>
                <Button
                  label={`Edit ${spec.noun}`}
                  variant="secondary"
                  size={touch}
                  onClick={() => setEditing(setting)}
                />
                {setting.value ? (
                  <Button
                    label={`Reset ${spec.noun}`}
                    variant="ghost"
                    size={touch}
                    isLoading={reset.isPending && reset.variables === setting.key}
                    onClick={() => reset.mutate(setting.key)}
                  />
                ) : null}
              </HStack>
            </VStack>
          );
        })
      )}
      {editing ? <SettingDialog setting={editing} onClose={() => setEditing(null)} /> : null}
    </VStack>
  );
}
