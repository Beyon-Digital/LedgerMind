"use client";

import { useState } from "react";

export type AuthContext = {
  userId: string;
  orgId: string;
  entityId: string;
};

const DEFAULT_CONTEXT: AuthContext = {
  userId: "demo-user",
  orgId: "demo-org",
  entityId: "demo-entity",
};

export function useAuthStore(): {
  context: AuthContext;
  setEntityId: (entityId: string) => void;
} {
  const [context, setContext] = useState<AuthContext>(DEFAULT_CONTEXT);

  const setEntityId = (entityId: string): void => {
    setContext((previous) => ({ ...previous, entityId }));
  };

  return { context, setEntityId };
}
