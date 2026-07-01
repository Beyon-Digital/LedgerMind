/**
 * `ChatEnvelope` builders — the pure constructors the `Realtime_Client` uses to
 * assemble the `/ws/chat` wire messages for bridge and direct-message sends
 * (Requirements 12.2, 12.5, 13.1, 13.3).
 *
 * The consumed contract (spec 3) carries `action`, `scope`, an
 * `authentication_token`, a `routing` block, and a `payload`. The load-bearing
 * guarantees enforced here are:
 *
 * - **The token rides `authentication_token`; identity is never client-set.**
 *   The server derives the sender from the token — the builders place no
 *   sender/user-identity field anywhere in the envelope (Requirements 12.1,
 *   12.5).
 * - **Bridge sends carry the body in `payload`.** `scope = "bridge"`,
 *   `routing.tenant_id` set to the active tenant, and the `BridgeBody`
 *   (`message_body` plus optional association) copied into `payload`
 *   (Requirement 12.2).
 * - **DM sends carry only ciphertext.** `scope = "dm"`,
 *   `routing.recipient_user_id` set, and `payload` containing solely
 *   `encrypted_payload` — no plaintext or extra field (Requirements 13.1,
 *   13.3).
 */

/**
 * The plaintext body of a bridge message. `message_body` is required; the
 * optional association links the message to a domain entity (for example a
 * transaction). This is what a bridge send places, verbatim, into the envelope
 * `payload`.
 */
export interface BridgeBody {
  message_body: string;
  associated_entity_type?: string;
  associated_entity_id?: string;
}

/**
 * The `/ws/chat` wire message. `authentication_token` carries the bearer from
 * which the server derives identity; `routing` carries the scope-appropriate
 * key; `payload` carries a bridge body or, for a DM, only the ciphertext.
 */
export interface ChatEnvelope {
  action: string;
  scope: "bridge" | "dm";
  authentication_token: string;
  routing: { tenant_id?: string; recipient_user_id?: string };
  payload: Record<string, unknown>;
}

/**
 * The default `action` verb stamped on every send. The server routes on
 * `scope`/`routing`, not on the action string; a single descriptive verb keeps
 * the envelope uniform for both bridge and DM sends.
 */
const SEND_ACTION = "send_message";

/**
 * Builds a bridge `ChatEnvelope`: `scope = "bridge"`, `routing.tenant_id` set
 * to the active tenant, and the `body` copied into `payload`. The `token` rides
 * `authentication_token`; no client-supplied sender identity is included
 * (Requirements 12.2, 12.5).
 */
export function buildBridgeEnvelope(
  token: string,
  tenantId: string,
  body: BridgeBody,
): ChatEnvelope {
  const payload: Record<string, unknown> = { message_body: body.message_body };
  if (body.associated_entity_type !== undefined) {
    payload.associated_entity_type = body.associated_entity_type;
  }
  if (body.associated_entity_id !== undefined) {
    payload.associated_entity_id = body.associated_entity_id;
  }

  return {
    action: SEND_ACTION,
    scope: "bridge",
    authentication_token: token,
    routing: { tenant_id: tenantId },
    payload,
  };
}

/**
 * Builds a direct-message `ChatEnvelope`: `scope = "dm"`,
 * `routing.recipient_user_id` set, and `payload` containing only the
 * `encrypted_payload` ciphertext. The `token` rides `authentication_token`; no
 * plaintext, sender identity, or extra field is included (Requirements 13.1,
 * 13.3).
 */
export function buildDmEnvelope(
  token: string,
  recipientUserId: string,
  ciphertext: string,
): ChatEnvelope {
  return {
    action: SEND_ACTION,
    scope: "dm",
    authentication_token: token,
    routing: { recipient_user_id: recipientUserId },
    payload: { encrypted_payload: ciphertext },
  };
}
