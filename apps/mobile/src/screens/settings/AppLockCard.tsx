//! App lock in Settings: one switch, named for the check this device has. It is
//! about this phone, not the workspace, so it sits beside Appearance.

import React, { useEffect, useState } from "react";
import {
  CardShell,
  NText,
  Skeleton,
  useTheme,
  Switch,
} from "@finops/ui-native";

import { deviceCheck, setAppLock, useAppLock } from "../../lib/app-lock";

export function AppLockCard(): React.JSX.Element {
  const { colors } = useTheme();
  const { enabled } = useAppLock();
  // Undefined until the device has answered; null when nothing is enrolled.
  const [check, setCheck] = useState<string | null | undefined>(undefined);

  useEffect(() => {
    let live = true;
    void deviceCheck().then((found) => {
      if (live) setCheck(found);
    });
    return () => {
      live = false;
    };
  }, []);

  const label = `Require ${check ?? "passcode"}`;

  return (
    <CardShell icon="shield" title="App lock">
      {check === undefined ? (
        <Skeleton height={44} radius={12} />
      ) : check === null && !enabled ? (
        <NText variant="body" color={colors.textSecondary}>
          Not available on this device
        </NText>
      ) : (
        <Switch
          label={label}
          checked={enabled}
          onCheckedChange={(on) => void setAppLock(on)}
        />
      )}
    </CardShell>
  );
}
