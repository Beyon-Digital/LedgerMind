//! What a form shows about drafts on this phone: the ones waiting, and the way
//! to keep what has been typed when the server cannot be reached.

import React, { useCallback, useEffect, useState } from "react";
import { View } from "react-native";
import {
  Button,
  CardShell,
  IconButton,
  ListRow,
  Notice,
  haptic,
  toast,
} from "@finops/ui-native";

import {
  keepDeviceDraft,
  listDeviceDrafts,
  onDeviceDrafts,
  removeDeviceDraft,
  type DeviceDraft,
  type DraftValues,
} from "../lib/device-drafts";
import { shortDate, useActiveTenant } from "../lib/ui-hooks";
import { confirmFirst } from "../screens/sales/parts";

export function useDeviceDrafts<Kind extends DraftValues["kind"]>(kind: Kind) {
  type Mine = DeviceDraft<Extract<DraftValues, { kind: Kind }>>;
  const tenant = useActiveTenant();
  const [drafts, setDrafts] = useState<Mine[]>([]);
  /** The draft this form was opened from. */
  const [openId, setOpenId] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let live = true;
    const load = () =>
      void listDeviceDrafts(tenant)
        .then((all) => {
          if (live)
            setDrafts(all.filter((d) => d.values.kind === kind) as Mine[]);
        })
        .catch(() => undefined);
    load();
    const stop = onDeviceDrafts(load);
    return () => {
      live = false;
      stop();
    };
  }, [tenant, kind]);
  const keep = useCallback(
    async (values: DraftValues): Promise<boolean> => {
      try {
        setOpenId(await keepDeviceDraft(tenant, values, openId));
        setFailed(false);
        haptic.success();
        toast.success("Kept on this phone");
        return true;
      } catch {
        setFailed(true);
        return false;
      }
    },
    [tenant, openId],
  );
  return {
    /** Waiting drafts, without the one that is open. */
    drafts: drafts.filter((draft) => draft.id !== openId),
    open: (draft: Mine) => setOpenId(draft.id),
    keep,
    failed,
    /** The open draft has been recorded: it is no longer needed. */
    sent: async () => {
      if (openId) await removeDeviceDraft(openId).catch(() => undefined);
      setOpenId(null);
    },
  };
}

export function DeviceDraftList<Values extends DraftValues>({
  drafts,
  describe,
  onOpen,
}: {
  drafts: DeviceDraft<Values>[];
  describe: (values: Values) => string;
  onOpen: (draft: DeviceDraft<Values>) => void;
}): React.JSX.Element | null {
  if (drafts.length === 0) return null;
  return (
    <CardShell icon="document" title="On this phone">
      {drafts.map((draft) => {
        const words = describe(draft.values);
        return (
          <View
            key={draft.id}
            style={{ flexDirection: "row", alignItems: "center" }}
          >
            <ListRow
              style={{ flex: 1, minWidth: 0 }}
              title={words}
              subtitle={`Not sent · ${shortDate(draft.saved_at)}`}
              onPress={() => onOpen(draft)}
            />
            <IconButton
              icon="close"
              variant="ghost"
              size={44}
              accessibilityLabel={`Delete ${words}`}
              onPress={() =>
                confirmFirst(
                  "Delete this draft?",
                  "Delete",
                  () => void removeDeviceDraft(draft.id),
                  { keep: "Keep", destructive: true },
                )
              }
            />
          </View>
        );
      })}
    </CardShell>
  );
}

/** Shown when the server cannot be reached and there is something to keep. */
export function KeepOnPhone({
  onKeep,
  failed,
}: {
  onKeep: () => void;
  failed: boolean;
}): React.JSX.Element {
  return (
    <Notice
      tone="warning"
      action={
        <Button variant="secondary" size="sm" onPress={onKeep}>
          Keep on this phone
        </Button>
      }
    >
      {failed ? "This phone could not keep it." : "Can’t reach the server."}
    </Notice>
  );
}
