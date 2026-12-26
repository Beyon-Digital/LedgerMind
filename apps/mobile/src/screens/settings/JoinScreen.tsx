//! Joining from an invite. An invite link opens this with its single-use token,
//! which is sent once per attempt; a retry is offered only when the server could
//! not have spent it (a network or server failure, never a 403 or 404). Without
//! a token, the person pastes the link they were sent. A firm's member link
//! pasted here is a different kind of token: it goes to the firm screen unspent.

import React, { useEffect, useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQueryClient } from "@tanstack/react-query";
import { ApiError } from "@finops/api-client";
import {
  Button,
  CompletionHero,
  FormField,
  NText,
  Notice,
  Spinner,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { workspaceKeys } from "../../lib/query";
import { acceptInvitation, inviteToken } from "../../lib/settings";
import { selectWorkspace } from "../../lib/workspace";

type Joined = { id: string; name: string };
type State =
  | { kind: "entering" }
  | { kind: "loading" }
  | { kind: "joined"; workspace: Joined }
  | { kind: "failed"; status: number | null };

/** One request per token while it is in flight, so a remount cannot send a
 * single-use token twice. */
const inFlight = new Map<string, Promise<Joined>>();

function accept(token: string): Promise<Joined> {
  const existing = inFlight.get(token);
  if (existing) return existing;
  const promise = acceptInvitation(token).finally(() => inFlight.delete(token));
  inFlight.set(token, promise);
  return promise;
}

const REFUSED: Record<number, string> = {
  403: "This link has already been used, has expired or was cancelled. Ask the owner for a new one.",
  404: "We couldn't find that invitation.",
};

export function JoinScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const client = useQueryClient();
  const params = useLocalSearchParams<{ token?: string }>();
  const [token, setToken] = useState<string | null>(params.token ?? null);
  const [state, setState] = useState<State>(
    params.token ? { kind: "loading" } : { kind: "entering" },
  );
  const [pasted, setPasted] = useState("");
  const [invalid, setInvalid] = useState(false);
  const [attempt, setAttempt] = useState(0);

  // A different invite link opened while this screen is already showing.
  useEffect(() => {
    if (params.token && params.token !== token) {
      setToken(params.token);
      setState({ kind: "loading" });
    }
    // Only a new address matters here, not what was typed since.
  }, [params.token]);

  useEffect(() => {
    if (!token) return;
    let live = true;
    accept(token)
      .then((workspace) => {
        if (!live) return;
        setState({ kind: "joined", workspace });
        void client.invalidateQueries({ queryKey: workspaceKeys.tenants() });
      })
      .catch((error: unknown) => {
        if (live)
          setState({
            kind: "failed",
            status: error instanceof ApiError ? error.status : null,
          });
      });
    return () => {
      live = false;
    };
  }, [token, attempt, client]);

  const submit = () => {
    const next = inviteToken(pasted);
    if (!next) {
      setInvalid(true);
      return;
    }
    if (/\/firm\/join\b/.test(pasted)) {
      router.replace({
        pathname: "/firm/join",
        params: { token: next },
      } as never);
      return;
    }
    setToken(next);
    setState({ kind: "loading" });
    setAttempt((n) => n + 1);
  };

  const home = () => router.replace("/home" as never);
  const refused =
    state.kind === "failed" && state.status !== null
      ? REFUSED[state.status]
      : undefined;

  return (
    <ScreenShell route="/join" title="Join a workspace">
      {state.kind === "entering" ? (
        <View style={{ gap: 4 }}>
          <FormField label="Invite link">
            <TextField
              accessibilityLabel="Invite link"
              value={pasted}
              invalid={invalid}
              autoCapitalize="none"
              autoCorrect={false}
              onChangeText={(text) => {
                setPasted(text);
                setInvalid(false);
              }}
              onSubmitEditing={submit}
            />
          </FormField>
          {invalid ? (
            <Notice tone="danger" style={{ marginBottom: 12 }}>
              This invitation link is incomplete. Ask the owner for a new link.
            </Notice>
          ) : null}
          <Button disabled={!pasted.trim()} onPress={submit}>
            Join
          </Button>
          <Button
            variant="ghost"
            style={{ alignSelf: "center" }}
            onPress={() => router.push("/firm/join" as never)}
          >
            Join a firm
          </Button>
        </View>
      ) : state.kind === "loading" ? (
        <View style={{ gap: 12, alignItems: "center", paddingVertical: 32 }}>
          <Spinner />
          <NText variant="body" color={colors.textSecondary}>
            Checking your invitation…
          </NText>
        </View>
      ) : state.kind === "joined" ? (
        <CompletionHero
          title={`You’ve joined ${state.workspace.name}`}
          primaryAction={
            <Button
              onPress={() => {
                selectWorkspace(state.workspace.id);
                home();
              }}
            >
              Open workspace
            </Button>
          }
        />
      ) : (
        <View style={{ gap: 12 }}>
          <NText variant="heading" color={colors.textPrimary}>
            We couldn’t add you
          </NText>
          {refused ? (
            <>
              <Notice tone="danger">{refused}</Notice>
              <Button variant="secondary" onPress={home}>
                Go to Home
              </Button>
            </>
          ) : (
            <>
              <Notice tone="danger">Something went wrong. Try again.</Notice>
              <Button
                variant="secondary"
                onPress={() => {
                  setState({ kind: "loading" });
                  setAttempt((n) => n + 1);
                }}
              >
                Try again
              </Button>
            </>
          )}
        </View>
      )}
    </ScreenShell>
  );
}
