//! Settings > Team: who can open this workspace, what they can do, and the
//! single-use invite links that bring new people in. Only owners may manage the
//! team. The one-time link lives in the invite sheet's state and is dropped when
//! it closes: never in the query cache, storage or logs.

import React, { useState } from "react";
import { Alert, Share, View } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Choice,
  EmptyState,
  ErrorState,
  FormField,
  NativeHost,
  NativeList,
  NativeRow,
  NativeSection,
  NText,
  Notice,
  RowSkeleton,
  Segmented,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import {
  changeMemberRole,
  createInviteLink,
  endMember,
  isForbidden,
  joinLink,
  listInviteLinks,
  listMembers,
  revokeInviteLink,
  roleChoices,
  roleLabel,
  settingsKeys,
  teamErrorMessage,
  type InviteLink,
  type Member,
} from "../../lib/settings";
import { useActiveTenant } from "../../lib/ui-hooks";

const STATUS_WORDS: Record<InviteLink["status"], string> = {
  PENDING: "Pending",
  ACCEPTED: "Accepted",
  REVOKED: "Revoked",
  EXPIRED: "Expired",
};

const EXPIRY = [
  { value: "24", label: "1 day" },
  { value: "72", label: "3 days" },
  { value: "168", label: "7 days" },
];

function when(iso: string | null): string {
  const date = new Date(iso ?? "");
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleDateString("en-GB", {
    day: "numeric",
    month: "short",
    year: "numeric",
  });
}

function linkLine(link: InviteLink): string {
  const dated =
    link.status === "ACCEPTED"
      ? `Accepted ${when(link.accepted_at)}`
      : link.status === "PENDING"
        ? `Expires ${when(link.expires_at)}`
        : link.status === "EXPIRED"
          ? `Expired ${when(link.expires_at)}`
          : `Created ${when(link.created_at)}`;
  return `${roleLabel(link.role)} · ${dated}`;
}

const nameOf = (member: Member): string => member.label?.trim() || "Member";

function InviteSheet({
  invitable,
  onCreated,
  onClose,
}: {
  invitable: readonly string[];
  onCreated: () => void;
  onClose: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const choices = roleChoices(invitable);
  const [role, setRole] = useState(
    choices.find((c) => c.value === "DATA_ENTRY")?.value ??
      choices[0]?.value ??
      "",
  );
  const [note, setNote] = useState("");
  const [ttl, setTtl] = useState("72");
  const [creating, setCreating] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [link, setLink] = useState<string | null>(null);

  const create = async () => {
    if (creating || link || !role) return;
    setCreating(true);
    setError(null);
    try {
      const trimmed = note.trim();
      const { token } = await createInviteLink({
        role,
        ttl_hours: Number(ttl),
        ...(trimmed ? { note: trimmed } : {}),
      });
      setLink(joinLink(token));
      onCreated();
    } catch (cause) {
      setError(teamErrorMessage(cause));
    } finally {
      setCreating(false);
    }
  };

  return (
    <Sheet open title="Invite someone" onClose={onClose}>
      {link ? (
        <View style={{ gap: 12 }}>
          <FormField label="Invite link">
            <NText variant="body" color={colors.textPrimary} selectable>
              {link}
            </NText>
          </FormField>
          <NText variant="small" color={colors.textSecondary}>
            Shown once. Single use.
          </NText>
          <Button
            icon="share"
            onPress={() => void Share.share({ message: link })}
          >
            Share link
          </Button>
          <Button variant="secondary" onPress={onClose}>
            Done
          </Button>
        </View>
      ) : (
        <View style={{ gap: 8 }}>
          <FormField label="Role">
            <View style={{ gap: 6 }}>
              {choices.map((choice) => (
                <Choice
                  key={choice.value}
                  title={choice.label}
                  selected={role === choice.value}
                  onPress={() => setRole(choice.value)}
                />
              ))}
            </View>
          </FormField>
          <FormField label="Who is this for?" hint="Optional">
            <TextField
              accessibilityLabel="Who is this for?"
              value={note}
              maxLength={120}
              editable={!creating}
              onChangeText={setNote}
            />
          </FormField>
          <FormField label="Link expires">
            <Segmented value={ttl} onChange={setTtl} options={EXPIRY} />
          </FormField>
          {error ? <Notice tone="danger">{error}</Notice> : null}
          <Button loading={creating} onPress={() => void create()}>
            Create link
          </Button>
        </View>
      )}
    </Sheet>
  );
}

export function TeamScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const members = useQuery({
    queryKey: settingsKeys.members(tenant),
    queryFn: ({ signal }) => listMembers({ signal }),
    retry: false,
  });
  const links = useQuery({
    queryKey: settingsKeys.inviteLinks(tenant),
    queryFn: ({ signal }) => listInviteLinks({ signal }),
    retry: false,
  });
  const [inviting, setInviting] = useState(false);
  const [openId, setOpenId] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const open = members.data?.find((m) => m.membership_id === openId) ?? null;

  const refreshMembers = () =>
    client.invalidateQueries({ queryKey: settingsKeys.members(tenant) });
  const refreshLinks = () =>
    client.invalidateQueries({ queryKey: settingsKeys.inviteLinks(tenant) });
  const failed = (cause: unknown) => setProblem(teamErrorMessage(cause));

  const changeRole = useMutation({
    meta: { success: "Role changed" },
    mutationFn: ({ member, role }: { member: Member; role: string }) =>
      changeMemberRole(member.membership_id, {
        expected_version: member.version,
        role,
      }),
    onMutate: () => setProblem(null),
    onError: failed,
    onSettled: () => refreshMembers(),
  });
  const remove = useMutation({
    meta: { success: "Removed" },
    mutationFn: (member: Member) =>
      endMember(member.membership_id, member.version),
    onMutate: () => setProblem(null),
    onSuccess: () => setOpenId(null),
    onError: failed,
    onSettled: () => refreshMembers(),
  });
  const revoke = useMutation({
    meta: { success: "Link revoked" },
    mutationFn: (link: InviteLink) => revokeInviteLink(link.id),
    onMutate: () => setProblem(null),
    onError: failed,
    onSettled: () => refreshLinks(),
  });
  const busy = changeRole.isPending || remove.isPending;

  const confirmRemove = (member: Member) =>
    Alert.alert(
      "Remove this person?",
      `${member.label?.trim() || "This member"} loses access immediately.`,
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Remove",
          style: "destructive",
          onPress: () => remove.mutate(member),
        },
      ],
    );
  const confirmRevoke = (link: InviteLink) =>
    Alert.alert(
      "Revoke this link?",
      `${link.note?.trim() || roleLabel(link.role)} can no longer use it.`,
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Revoke",
          style: "destructive",
          onPress: () => revoke.mutate(link),
        },
      ],
    );

  const forbidden = isForbidden(members.error) || isForbidden(links.error);
  const invitable = links.data?.invitable_roles ?? [];

  return (
    <ScreenShell
      route="/settings/team"
      title="Team"
      scroll={false}
      bleed
      headerActions={
        links.data && !forbidden
          ? [
              {
                icon: "plus",
                label: "Invite someone",
                onPress: () => setInviting(true),
              },
            ]
          : []
      }
    >
      {forbidden ? (
        <EmptyState
          icon="shield"
          title="Only a workspace owner can manage the team."
        />
      ) : members.isPending ? (
        <View
          accessibilityLabel="Loading team"
          style={{ padding: 16, gap: 10 }}
        >
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : members.isError ? (
        <ErrorState
          title="We couldn't load the team."
          onRetry={() => void members.refetch()}
        />
      ) : (
        <>
          {(problem && !open) || links.isError ? (
            <View style={{ paddingHorizontal: 16, gap: 8 }}>
              {problem && !open ? (
                <Notice tone="danger">{problem}</Notice>
              ) : null}
              {links.isError ? (
                <Notice
                  tone="danger"
                  action={
                    <Button
                      variant="ghost"
                      size="sm"
                      onPress={() => void links.refetch()}
                    >
                      Try again
                    </Button>
                  }
                >
                  {"We couldn't load the invite links."}
                </Notice>
              ) : null}
            </View>
          ) : null}
          {members.data.length === 0 ? (
            <EmptyState icon="users" title="No members yet." />
          ) : null}
          <NativeHost>
            <NativeList
              onRefresh={async () => {
                await Promise.all([members.refetch(), links.refetch()]);
              }}
            >
              <NativeSection title="People">
                {members.data.map((member) => (
                  <NativeRow
                    key={member.membership_id}
                    title={nameOf(member)}
                    subtitle={roleLabel(member.role)}
                    value={member.is_you ? "You" : undefined}
                    onPress={() => {
                      setProblem(null);
                      setOpenId(member.membership_id);
                    }}
                  />
                ))}
              </NativeSection>
              {links.data?.items.length ? (
                <NativeSection title="Invite links">
                  {links.data.items.map((link) => (
                    <NativeRow
                      key={link.id}
                      title={link.note?.trim() || "No note"}
                      subtitle={linkLine(link)}
                      value={STATUS_WORDS[link.status] ?? link.status}
                      tone={link.status === "ACCEPTED" ? "success" : "neutral"}
                      onPress={
                        link.status === "PENDING"
                          ? () => confirmRevoke(link)
                          : undefined
                      }
                    />
                  ))}
                </NativeSection>
              ) : null}
            </NativeList>
          </NativeHost>
        </>
      )}

      {open ? (
        <Sheet open title={nameOf(open)} onClose={() => setOpenId(null)}>
          <View style={{ gap: 8 }}>
            <FormField label="Role">
              <View style={{ gap: 6 }}>
                {roleChoices(invitable, open.role).map((choice) => (
                  <Choice
                    key={choice.value}
                    title={choice.label}
                    selected={open.role === choice.value}
                    onPress={() => {
                      if (!busy && choice.value !== open.role)
                        changeRole.mutate({ member: open, role: choice.value });
                    }}
                  />
                ))}
              </View>
            </FormField>
            {problem ? <Notice tone="danger">{problem}</Notice> : null}
            <Button
              variant="danger"
              disabled={busy}
              onPress={() => confirmRemove(open)}
            >
              Remove
            </Button>
          </View>
        </Sheet>
      ) : null}
      {inviting ? (
        <InviteSheet
          invitable={invitable}
          onCreated={() => void refreshLinks()}
          onClose={() => setInviting(false)}
        />
      ) : null}
    </ScreenShell>
  );
}
