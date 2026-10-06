import React, { useEffect, useState } from "react";
import { Redirect } from "expo-router";
import { useSyncExternalStore } from "react";

import { onAuthChange, readAccessToken, restoreSession } from "../lib/auth";

export default function Index(): React.JSX.Element | null {
  const token = useSyncExternalStore(
    onAuthChange,
    readAccessToken,
    readAccessToken,
  );
  const [restored, setRestored] = useState(token !== null);

  useEffect(() => {
    if (token === null) {
      // Module cache can be empty while SecureStore still holds the session
      // (JS reload / back-navigation to the root) — restore before deciding.
      void restoreSession().then(() => setRestored(true));
    }
  }, [token]);

  if (!restored) return null;
  return <Redirect href={token ? "/home" : "/sign-in"} />;
}
