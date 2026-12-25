//! Sending one issued document: who it goes to, what happened to each email, and
//! the links the customer can use. An email reaches someone outside, so sending
//! is confirmed by a sheet that names them.

import React, { useState } from "react";
import { Share, StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  documentsOutApi,
  documentsOutReason,
  formatAmount,
  type DocumentDelivery,
  type DocumentLink,
} from "@finops/api-client";
import {
  Button,
  DataCard,
  EmptyState,
  ErrorState,
  Kv,
  ListRow,
  Notice,
  NText,
  useTheme,
} from "@finops/ui-native";

import { CommandSheet } from "../../components/command-sheet";
import { ScreenShell } from "../../components/shell";
import { Refused } from "../../lib/attempt-key";
import { useCan } from "../../lib/items";
import { stale, workspaceKeys } from "../../lib/query";
import {
  DELIVERY,
  opened,
  sendingKeys,
  sendingRefusal,
  when,
} from "../../lib/sending";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { confirmFirst, useSalesCommand } from "../sales/parts";
import { getDocumentHeader, listCommercialContacts } from "./api";
import { documentRef } from "./model";
import { LaneLoading } from "./shared";

const styles = StyleSheet.create({
  // Under the row's own words, past its icon.
  under: {
    paddingLeft: 62,
    paddingBottom: 12,
    gap: 8,
    alignItems: "flex-start",
  },
});

/** How long a new customer link works. */
const LINK_DAYS = 90;

/** The shared calls hand back the receipt's result. A refusal that arrives as
 * an answer has none, and is not a success. */
function done<T extends object>(result: T | null | undefined): T {
  if (!result) throw new Refused("");
  return result;
}

function Email({
  row,
  onRetry,
  retrying,
  busy,
}: {
  row: DocumentDelivery;
  onRetry: (() => void) | null;
  retrying: boolean;
  busy: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const state = DELIVERY[row.status] ?? DELIVERY.QUEUED;
  const said =
    row.status === "DELIVERED"
      ? opened(row.link_views)
      : row.reason
        ? documentsOutReason(row.reason)
        : null;
  return (
    <View>
      <ListRow
        icon="mail"
        title={row.recipient_address ?? "Customer"}
        subtitle={[
          row.purpose === "REMINDER" ? "Reminder" : null,
          when(row.created_at),
        ]
          .filter(Boolean)
          .join(" · ")}
        status={state}
      />
      <View style={styles.under}>
        {said ? (
          <NText variant="small" color={colors.textSecondary}>
            {said}
          </NText>
        ) : null}
        {row.status === "DEAD" && onRetry ? (
          <Button
            size="sm"
            variant="secondary"
            loading={retrying}
            disabled={busy}
            accessibilityLabel={`Try again: ${row.recipient_address ?? "customer"}`}
            onPress={onRetry}
          >
            Try again
          </Button>
        ) : null}
      </View>
    </View>
  );
}

export function SendScreen(): React.JSX.Element {
  const { headerId = "" } = useLocalSearchParams<{ headerId: string }>();
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const can = useCan();
  const key = sendingKeys.document(tenant, headerId);

  const header = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "header"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
  });
  const contacts = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });
  const issued = header.data?.status === "ISSUED";
  const party = header.data?.party_id ?? "";
  const deliveries = useQuery({
    queryKey: [...key, "deliveries"],
    // The worker sends it a moment after it is queued.
    staleTime: 0,
    enabled: issued,
    queryFn: ({ signal }) => documentsOutApi.deliveries(headerId, { signal }),
  });
  const links = useQuery({
    queryKey: [...key, "links"],
    staleTime: 0,
    enabled: issued,
    queryFn: ({ signal }) =>
      documentsOutApi.links({ header_id: headerId }, { signal }),
  });
  const preferences = useQuery({
    queryKey: sendingKeys.preferences(tenant, party),
    staleTime: stale.feed,
    enabled: issued && party !== "",
    queryFn: ({ signal }) =>
      documentsOutApi.emailPreferences(party, { signal }),
  });
  const refresh = () => client.invalidateQueries({ queryKey: key });

  const customer = contacts.data?.find((entry) => entry.party_id === party);
  const email = customer?.email ?? null;
  const rows = deliveries.data?.items ?? [];
  const live = (links.data?.items ?? []).filter(
    (link) => link.state === "LIVE" && link.url,
  );
  const sentBefore = rows.some(
    (row) => row.purpose !== "REMINDER" && row.status !== "CANCELLED",
  );
  const blocked = preferences.data?.all_blocked === true;

  const [asking, setAsking] = useState(false);
  /** Fixed when the question is asked, so trying again is the same email. */
  const [again, setAgain] = useState<number | undefined>(undefined);
  const send = useSalesCommand({
    prefix: "document-send",
    run: async (attempt) =>
      done(await documentsOutApi.send({ headerId, again }, attempt)),
    fallback: "It could not be sent.",
    words: sendingRefusal,
    success: email ? `Queued for ${email}` : "Queued",
    onDone: () => {
      setAsking(false);
      return refresh();
    },
  });
  const ask = () => {
    // A number above any used before; an unanswered try keeps its own.
    if (!send.unknown)
      setAgain(sentBefore ? Math.floor(Date.now() / 1000) : undefined);
    setAsking(true);
  };

  const [acting, setActing] = useState("");
  const retry = useSalesCommand({
    prefix: "document-resend",
    run: async (attempt) =>
      done(await documentsOutApi.retryDelivery(acting, attempt)),
    fallback: "It could not be sent.",
    words: sendingRefusal,
    success: "Queued",
    onDone: refresh,
  });
  const revoke = useSalesCommand({
    prefix: "document-link-off",
    run: async (attempt) =>
      done(await documentsOutApi.revokeLink(acting, attempt)),
    fallback: "The link is still on. Try again.",
    words: sendingRefusal,
    success: "Link turned off",
    onDone: refresh,
  });
  const share = (link: DocumentLink) =>
    void Share.share({ message: link.url! }).catch(() => undefined);
  const makeLink = useSalesCommand({
    prefix: "document-link",
    run: async (attempt) => {
      try {
        return await documentsOutApi.createLink(
          { header_id: headerId },
          LINK_DAYS,
          attempt,
        );
      } catch (error) {
        // An answer without a link is a refusal with no reason given.
        if (error instanceof TypeError) throw new Refused("");
        throw error;
      }
    },
    fallback: "The link could not be made.",
    words: sendingRefusal,
    onDone: (link) => {
      if (link.url) share(link);
      return refresh();
    },
  });

  const title = "Send";
  if (header.isError || contacts.isError)
    return (
      <ScreenShell route="/money/incoming" title={title}>
        <ErrorState
          title="Couldn’t load this document"
          body={queryError(header.error ?? contacts.error)}
          onRetry={() => {
            void header.refetch();
            void contacts.refetch();
          }}
        />
      </ScreenShell>
    );
  if (header.isPending || contacts.isPending)
    return (
      <ScreenShell route="/money/incoming" title={title}>
        <LaneLoading />
      </ScreenShell>
    );
  if (!header.data || !issued)
    return (
      <ScreenShell route="/money/incoming" title={title}>
        <EmptyState
          icon="document"
          title={header.data ? "Issue it first" : "Document not found"}
        />
      </ScreenShell>
    );

  const document = header.data;
  const reference = documentRef(document);
  const maySend = can("document_delivery.dispatch");
  const mayLink = can("commercial.document_link.create");
  const problem = [retry, revoke, makeLink].find((command) => command.error);
  const name = customer?.name ?? "This customer";
  return (
    <ScreenShell
      route="/money/incoming"
      title={title}
      headerActions={
        mayLink || live.length > 0
          ? [
              {
                icon: "share",
                label: "Share a customer link",
                onPress: () =>
                  live[0]
                    ? share(live[0])
                    : !makeLink.pending && makeLink.start(),
              },
            ]
          : []
      }
    >
      <View>
        <Kv label="Document" value={reference} />
        <Kv
          label="Amount"
          value={formatAmount(document.gross_total, document.currency)}
        />
        <Kv label="To" value={email ?? "No email address"} />
      </View>
      {blocked ? (
        <Notice tone="info">{`${name} asked not to receive email.`}</Notice>
      ) : null}
      {problem ? (
        <Notice tone={problem.unknown ? "warning" : "danger"}>
          {problem.error}
        </Notice>
      ) : null}
      {!email ? (
        <Button
          block
          variant="secondary"
          onPress={() =>
            router.push(`/contacts/${encodeURIComponent(party)}` as never)
          }
        >
          Add an email address
        </Button>
      ) : maySend && !blocked ? (
        <Button
          block
          icon="send"
          disabled={deliveries.isPending || deliveries.isError}
          onPress={ask}
        >
          {sentBefore ? "Send again" : "Send"}
        </Button>
      ) : null}
      <DataCard
        icon="mail"
        title="Emails"
        loading={deliveries.isPending}
        error={
          deliveries.error ? { message: queryError(deliveries.error) } : null
        }
        onRetry={() => void deliveries.refetch()}
        empty={{ title: "Not sent yet" }}
      >
        {rows.map((row) => (
          <Email
            key={row.intent_id}
            row={row}
            busy={retry.pending}
            retrying={retry.pending && acting === row.intent_id}
            onRetry={
              can("document_delivery.requeue")
                ? () => {
                    setActing(row.intent_id);
                    confirmFirst(
                      `Send to ${row.recipient_address ?? name} again?`,
                      "Send",
                      () => retry.start(),
                    );
                  }
                : null
            }
          />
        ))}
      </DataCard>
      {live.length > 0 ? (
        <DataCard icon="link" title="Customer links">
          {live.map((link) => {
            const day = when(link.created_at);
            return (
              <View key={link.link_id}>
                <ListRow
                  title={opened(link.views)}
                  subtitle={`Made ${day} · until ${shortDate(link.expires_at)}`}
                />
                <View
                  style={{ flexDirection: "row", gap: 8, paddingBottom: 8 }}
                >
                  <Button
                    size="sm"
                    variant="secondary"
                    icon="share"
                    accessibilityLabel={`Share the link made ${day}`}
                    onPress={() => share(link)}
                  >
                    Share
                  </Button>
                  {can("commercial.document_link.revoke") ? (
                    <Button
                      size="sm"
                      variant="ghost"
                      loading={revoke.pending && acting === link.link_id}
                      disabled={revoke.pending}
                      accessibilityLabel={`Turn off the link made ${day}`}
                      onPress={() => {
                        setActing(link.link_id);
                        confirmFirst(
                          "Turn this link off? The customer can no longer open it.",
                          "Turn off",
                          () => revoke.start(),
                          { destructive: true },
                        );
                      }}
                    >
                      Turn off
                    </Button>
                  ) : null}
                </View>
              </View>
            );
          })}
        </DataCard>
      ) : null}
      <CommandSheet
        open={asking}
        title={sentBefore ? `Send ${reference} again?` : `Send ${reference}?`}
        detail={`To ${email} · ${formatAmount(document.gross_total, document.currency)}`}
        confirm="Send"
        command={send}
        onClose={() => setAsking(false)}
      />
    </ScreenShell>
  );
}
