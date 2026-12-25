//! Joining an accounting firm from a member link. The link opens this with its
//! single-use token, which is sent once per attempt; a retry is offered only
//! when the server could not have spent it (a network or server failure, never
//! a 403 or 404). Without a token, the person pastes the link they were sent.
//! Someone already in the firm keeps their role and the link stays unspent.

import React, { useEffect, useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQueryClient } from "@tanstack/react-query";
import {
  ApiError,
  firmApi,
  firmRoleLabel,
  type FirmMembership,
} from "@finops/api-client";
import {
  Badge,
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
import { firmKeys } from "../../lib/firm";
import { inviteToken } from "../../lib/settings";

type State =
  | { kind: "entering" }
  | { kind: "loading" }
  | { kind: "joined"; firm: FirmMembership }
  | { kind: "failed"; status: number | null };

/** One request per token while it is in flight, so a remount cannot send a
 * single-use token twice. */
const inFlight = new Map<string, Promise<FirmMembership>>();

function accept(token: string): Promise<FirmMembership> {
  const existing = inFlight.get(token);
  if (existing) return existing;
  const promise = firmApi
    .acceptMemberLink(token)
    .finally(() => inFlight.delete(token));
  inFlight.set(token, promise);
  return promise;
}

const REFUSED: Record<number, string> = {
  403: "This link has already been used, has expired or was withdrawn. Ask a partner for a new one.",
  404: "We couldn't find that firm.",
};

export function JoinFirmScreen(): React.JSX.Element {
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

  // A different firm link opened while this screen is already showing.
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
      .then((firm) => {
        if (!live) return;
        setState({ kind: "joined", firm });
        void client.invalidateQueries({ queryKey: firmKeys.all() });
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
    setToken(next);
    setState({ kind: "loading" });
    setAttempt((n) => n + 1);
  };

  const refused =
    state.kind === "failed" && state.status !== null
      ? REFUSED[state.status]
      : undefined;

  return (
    <ScreenShell route="/firm/join" title="Join a firm">
      {state.kind === "entering" ? (
        <View style={{ gap: 4 }}>
          <FormField label="Firm link">
            <TextField
              accessibilityLabel="Firm link"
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
              This link is incomplete. Ask a partner for a new link.
            </Notice>
          ) : null}
          <Button disabled={!pasted.trim()} onPress={submit}>
            Join
          </Button>
        </View>
      ) : state.kind === "loading" ? (
        <View style={{ gap: 12, alignItems: "center", paddingVertical: 32 }}>
          <Spinner />
          <NText variant="body" color={colors.textSecondary}>
            Checking your link…
          </NText>
        </View>
      ) : state.kind === "joined" ? (
        <CompletionHero
          title={`You’ve joined ${state.firm.name}`}
          primaryAction={
            <Button onPress={() => router.replace("/firm" as never)}>
              See clients
            </Button>
          }
        >
          <Badge tone="accent">{firmRoleLabel(state.firm.firm_role)}</Badge>
        </CompletionHero>
      ) : (
        <View style={{ gap: 12 }}>
          <NText variant="heading" color={colors.textPrimary}>
            We couldn’t add you
          </NText>
          {refused ? (
            <>
              <Notice tone="danger">{refused}</Notice>
              <Button
                variant="secondary"
                onPress={() => router.replace("/home" as never)}
              >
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
