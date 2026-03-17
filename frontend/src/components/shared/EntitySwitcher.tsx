"use client";

import { useAuthStore } from "../../lib/stores/auth-store";

const ENTITIES = ["demo-entity", "demo-entity-2", "demo-entity-3"];

export function EntitySwitcher(): JSX.Element {
  const { context, setEntityId } = useAuthStore();

  return (
    <label>
      Entity
      <select value={context.entityId} onChange={(event) => setEntityId(event.target.value)}>
        {ENTITIES.map((entityId) => (
          <option key={entityId} value={entityId}>
            {entityId}
          </option>
        ))}
      </select>
    </label>
  );
}
