//! AI settings: Autonomy (a person who may manage policy chooses a preset and
//! confirms what will start; anyone else, and anyone looking at a custom set,
//! reads it), what always needs a person and what Copilot can never do
//! (ai-first-surface 5.1), the models, the person's private notes and the tool
//! count. The server enforces the limits.

import React, { useState } from "react";
import { Alert, View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  applyRefusal,
  canonicalCap,
  capError,
  confirmWords,
  formatAmount,
  hasNoActivePolicy,
  type Autonomy,
  type PresetChoice,
} from "@finops/api-client";
import {
  Badge,
  Button,
  Choice,
  FormField,
  ListRow,
  Notice,
  NText,
  RowSkeleton,
  SectionTitle,
  TextField,
  useTheme,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { Disclosure } from "../../components/disclosure";
import {
  creditLabel,
  isOut,
  OUT_OF_CREDITS,
  signedCredits,
} from "../../lib/ai-credits";
import { ScreenShell } from "../../components/shell";
import { useApplyPreset, useAutonomy } from "../../lib/autonomy-hooks";
import {
  useAiCredits,
  useCopilotCapabilities,
  useCopilotModels,
} from "../../lib/copilot-hooks";
import { stale } from "../../lib/query";
import {
  ForgetError,
  forgetMemoryNote,
  listMemoryNotes,
  settingsKeys,
  type MemoryNote,
} from "../../lib/settings";
import { refusalReason } from "../../lib/surface-commands";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";

type Saved = { tone: "positive" | "danger"; words: string };

/** The two presets and the cap for Routine. Keyed by the active revision, so a
 * change made elsewhere (or here) resets the choice to what is in force. */
function PresetForm({
  autonomy,
  onNotice,
}: {
  autonomy: Autonomy;
  onNotice: (notice: Saved | null) => void;
}): React.JSX.Element {
  const apply = useApplyPreset();
  const base = autonomy.base_currency;
  const [choice, setChoice] = useState<PresetChoice["preset"] | null>(
    autonomy.preset === "custom" ? null : autonomy.preset,
  );
  const [cap, setCap] = useState(autonomy.cap ?? "");

  const canonical = canonicalCap(cap);
  const error = choice === "routine_on_its_own" ? capError(cap, base) : null;
  const changed =
    choice !== null &&
    (choice !== autonomy.preset ||
      (choice === "routine_on_its_own" && canonical !== autonomy.cap));
  const ready =
    changed && (choice === "review_everything" || canonical !== null);

  const choose = (next: PresetChoice["preset"]) => {
    if (apply.isPending) return;
    setChoice(next);
    onNotice(null);
  };

  // Handled where the request is made: the refetch that follows re-keys this
  // form, and a callback bound to an unmounted form would never run.
  const send = async (preset: PresetChoice["preset"]) => {
    onNotice(null);
    try {
      const result = await apply.mutateAsync({
        preset,
        expected_policy_revision: autonomy.revision,
        ...(preset === "routine_on_its_own" && canonical
          ? { cap: canonical, currency: base }
          : {}),
      });
      onNotice({
        tone: "positive",
        words:
          result.preset === "routine_on_its_own"
            ? `Routine on its own is on, up to ${formatAmount(result.cap, result.currency ?? base)}.`
            : "Review everything is on.",
      });
    } catch (failure) {
      onNotice({
        tone: "danger",
        words: applyRefusal(refusalReason(failure), base).words,
      });
    }
  };

  const confirm = () => {
    if (choice === null || !ready) return;
    const words = confirmWords(
      choice,
      canonical,
      base,
      autonomy.preset === "custom" && !hasNoActivePolicy(autonomy),
    );
    const effect =
      choice === "routine_on_its_own"
        ? `Copilot posts journals up to ${formatAmount(canonical, base)} without approval.`
        : "Every change will wait for approval.";
    Alert.alert(words.title, [effect, words.note].filter(Boolean).join(" "), [
      { text: "Cancel", style: "cancel" },
      { text: "Change autonomy", onPress: () => void send(choice) },
    ]);
  };

  return (
    <View style={{ gap: 8 }}>
      <SectionTitle icon="shield" title="Autonomy" />
      <Choice
        title="Review everything"
        selected={choice === "review_everything"}
        onPress={() => choose("review_everything")}
      />
      <Choice
        title="Routine on its own"
        subtitle="Posts journals under your cap"
        selected={choice === "routine_on_its_own"}
        onPress={() => choose("routine_on_its_own")}
      />
      {choice === "routine_on_its_own" ? (
        <FormField label={`Journal cap (${base})`}>
          <TextField
            accessibilityLabel="Journal cap"
            value={cap}
            invalid={!!error}
            keyboardType="decimal-pad"
            autoCorrect={false}
            editable={!apply.isPending}
            style={{ fontVariant: ["tabular-nums"] }}
            onChangeText={(text) => {
              setCap(text);
              onNotice(null);
            }}
          />
          {error ? (
            <Notice tone="danger" style={{ marginTop: 8 }}>
              {error}
            </Notice>
          ) : null}
        </FormField>
      ) : null}
      <Button disabled={!ready} loading={apply.isPending} onPress={confirm}>
        Save
      </Button>
    </View>
  );
}

function AutonomySection(): React.JSX.Element {
  const { colors } = useTheme();
  const read = useAutonomy();
  const [notice, setNotice] = useState<Saved | null>(null);
  const autonomy = read.data;

  if (read.isLoading)
    return (
      <View accessibilityLabel="Loading autonomy settings" style={{ gap: 10 }}>
        <RowSkeleton />
        <RowSkeleton />
      </View>
    );
  if (!autonomy)
    return (
      <View style={{ gap: 8 }}>
        <Notice tone="danger">
          {`Couldn’t load the autonomy settings. ${queryError(read.error)}`}
        </Notice>
        <Button variant="secondary" onPress={() => void read.refetch()}>
          Try again
        </Button>
      </View>
    );

  return (
    <View style={{ gap: 12 }}>
      {hasNoActivePolicy(autonomy) ? (
        <NText variant="strong" color={colors.textPrimary}>
          No policy is active
        </NText>
      ) : autonomy.preset === "custom" ? (
        <View style={{ gap: 6 }}>
          <SectionTitle icon="settings" title="Custom rules" />
          {autonomy.rules.map((rule) => (
            <NText
              key={rule.rule_key}
              variant="label"
              color={colors.textSecondary}
            >
              {rule.words}
            </NText>
          ))}
        </View>
      ) : null}
      {notice ? <Notice tone={notice.tone}>{notice.words}</Notice> : null}
      {autonomy.can_change ? (
        <PresetForm
          key={`${autonomy.revision}:${autonomy.preset}:${autonomy.cap ?? ""}`}
          autonomy={autonomy}
          onNotice={setNotice}
        />
      ) : (
        <View style={{ gap: 6 }}>
          <SectionTitle
            icon="shield"
            title="Autonomy"
            aside={<Badge tone="neutral">{autonomy.label}</Badge>}
          />
          {autonomy.cap ? (
            <NText variant="label" color={colors.textSecondary}>
              {`Cap: ${formatAmount(autonomy.cap, autonomy.currency)}`}
            </NText>
          ) : null}
          <NText variant="label" color={colors.textSecondary}>
            {autonomy.who_can_change}
          </NText>
        </View>
      )}
      <Limits
        icon="users"
        title="Always needs a person"
        items={autonomy.always_person}
      />
      <Limits icon="close" title="Copilot can never" items={autonomy.never} />
    </View>
  );
}

/** The server's own words for a limit, one line each. */
function Limits({
  icon,
  title,
  items,
}: {
  icon: IconName;
  title: string;
  items: readonly string[];
}): React.JSX.Element | null {
  const { colors } = useTheme();
  if (items.length === 0) return null;
  return (
    <View style={{ gap: 6 }}>
      <SectionTitle icon={icon} title={title} />
      {items.map((item) => (
        <NText key={item} variant="label" color={colors.textSecondary}>
          {`• ${item}`}
        </NText>
      ))}
    </View>
  );
}

function ModelSection(): React.JSX.Element {
  const models = useCopilotModels();
  return (
    <View style={{ gap: 6 }}>
      <SectionTitle icon="sparkles" title="Model" />
      {models.isLoading ? <RowSkeleton /> : null}
      {models.isError ? (
        <Notice
          tone="danger"
          action={
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void models.refetch()}
            >
              Try again
            </Button>
          }
        >
          {queryError(models.error)}
        </Notice>
      ) : null}
      {models.data?.models.map((model) => (
        <ListRow
          key={`${model.provider_id}/${model.model_id}`}
          icon={model.vision ? "image" : model.tools ? "tool" : "message"}
          title={model.model_id}
          subtitle={`${model.provider_id} · ${model.tools ? "tools" : "no tools"}${model.vision ? " · vision" : ""}`}
          status={
            model.auto_default
              ? { label: "Default", tone: "accent" }
              : undefined
          }
        />
      ))}
    </View>
  );
}

const ORIGIN: Record<MemoryNote["origin"], string> = {
  person: "Saved by you",
  model: "Saved by Copilot",
  unknown: "Saved earlier",
};

function savedOn(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return "";
  return at.toLocaleDateString("en-GB", {
    day: "numeric",
    month: "short",
    year: "numeric",
  });
}

function NotesSection(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [problem, setProblem] = useState("");
  const notes = useQuery({
    queryKey: settingsKeys.memoryNotes(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listMemoryNotes({ signal }),
  });
  const forget = useMutation({
    meta: { success: "Note forgotten" },
    mutationFn: forgetMemoryNote,
    onMutate: () => setProblem(""),
    onError: (error) =>
      setProblem(
        error instanceof ForgetError && error.kind === "changed"
          ? "This note changed, so it was not forgotten. The list is up to date; try again if you still want it gone."
          : "Could not forget this note. Nothing changed, so you can try again.",
      ),
    // On success the row goes; on a conflict the list shows what changed.
    onSettled: () =>
      client.invalidateQueries({
        queryKey: settingsKeys.memoryNotes(tenant),
      }),
  });

  const confirm = (note: MemoryNote) =>
    Alert.alert(
      "Forget this note?",
      "Copilot stops using it. The audit record stays.",
      [
        { text: "Keep note", style: "cancel" },
        {
          text: "Forget note",
          style: "destructive",
          onPress: () => forget.mutate(note),
        },
      ],
    );

  return (
    <View style={{ gap: 8 }}>
      <SectionTitle icon="book" title="Private notes" />
      {problem ? <Notice tone="danger">{problem}</Notice> : null}
      {notes.isLoading ? (
        <RowSkeleton />
      ) : notes.isError ? (
        <Notice
          tone="danger"
          action={
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void notes.refetch()}
            >
              Try again
            </Button>
          }
        >
          Could not load your notes.
        </Notice>
      ) : notes.data?.length ? (
        notes.data.map((note) => (
          <View
            key={note.evidence_id}
            style={{ flexDirection: "row", alignItems: "center", gap: 12 }}
          >
            <View style={{ flex: 1, gap: 2 }}>
              <NText variant="body" color={colors.textPrimary}>
                {note.summary}
              </NText>
              <NText variant="small" color={colors.textTertiary}>
                {`${ORIGIN[note.origin]} · ${savedOn(note.saved_at)}`}
              </NText>
            </View>
            <Button
              variant="ghost"
              size="sm"
              accessibilityLabel={`Forget note: ${note.summary}`}
              disabled={forget.isPending}
              onPress={() => confirm(note)}
            >
              Forget
            </Button>
          </View>
        ))
      ) : (
        <NText variant="small" color={colors.textTertiary}>
          No notes yet.
        </NText>
      )}
    </View>
  );
}

/** The balance, and what it was last spent on. */
function CreditsSection(): React.JSX.Element {
  const { colors } = useTheme();
  const credits = useAiCredits();
  const data = credits.data;
  return (
    <View style={{ gap: 8 }}>
      <SectionTitle icon="wallet" title="AI credits" />
      {credits.isPending ? (
        <RowSkeleton />
      ) : !data ? (
        <Notice
          tone="danger"
          action={
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void credits.refetch()}
            >
              Try again
            </Button>
          }
        >
          {queryError(credits.error)}
        </Notice>
      ) : (
        <>
          <NText variant="heading" color={colors.textPrimary}>
            {`${formatAmount(data.balance, null)} ${data.unit}`}
          </NText>
          {isOut(data) ? (
            <Notice tone="warning">{OUT_OF_CREDITS}</Notice>
          ) : null}
          {data.recent.length > 0 ? (
            <Disclosure label="Activity">
              {data.recent.map((entry) => (
                <ListRow
                  key={entry.id}
                  title={creditLabel(entry)}
                  subtitle={shortDate(entry.at)}
                  amount={signedCredits(entry.amount)}
                />
              ))}
            </Disclosure>
          ) : null}
        </>
      )}
    </View>
  );
}

function ToolsSection(): React.JSX.Element | null {
  const { colors } = useTheme();
  const capabilities = useCopilotCapabilities();
  const domains = capabilities.data?.domains ?? [];
  if (capabilities.isError)
    return <Notice tone="danger">{queryError(capabilities.error)}</Notice>;
  if (domains.length === 0) return null;
  const total = domains.reduce((n, domain) => n + domain.tools.length, 0);
  return (
    <Disclosure label={`Available tools (${total})`}>
      {domains.map((domain) => (
        <NText key={domain.domain} variant="small" color={colors.textSecondary}>
          {`${domain.domain} · ${domain.tools.length}`}
        </NText>
      ))}
    </Disclosure>
  );
}

export function AiSettingsScreen(): React.JSX.Element {
  const router = useRouter();
  return (
    <ScreenShell
      route="/ask/settings"
      title="AI settings"
      scrollProps={{ keyboardShouldPersistTaps: "handled" }}
      headerActions={[
        {
          icon: "clock",
          label: "AI activity",
          onPress: () => router.push("/ask/activity" as never),
        },
      ]}
    >
      <View style={{ gap: 24 }}>
        <AutonomySection />
        <ModelSection />
        <CreditsSection />
        <NotesSection />
        <ToolsSection />
      </View>
    </ScreenShell>
  );
}
