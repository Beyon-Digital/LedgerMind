-- Which attachments are of a workspace the firm's own person created for a
-- client, and when that workspace passed to its client: from then on the firm's
-- people hold it through the firm only. Every statement can run again.
ALTER TABLE global_catalog.firm_clients
    ADD COLUMN IF NOT EXISTS created_by_firm BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS handed_over_at TIMESTAMPTZ;

-- Attachments made before this: the creator attached their own firm, without a
-- client link.
UPDATE global_catalog.firm_clients c
   SET created_by_firm = TRUE
 WHERE c.status = 'ACTIVE' AND NOT c.created_by_firm
   AND EXISTS (SELECT 1 FROM global_catalog.firm_members f
                WHERE f.firm_id = c.firm_id AND f.user_id = c.attached_by)
   AND NOT EXISTS (SELECT 1 FROM global_catalog.firm_links l
                    WHERE l.firm_id = c.firm_id AND l.kind = 'CLIENT'
                      AND l.used_by = c.attached_by)
   AND EXISTS (SELECT 1 FROM global_catalog.tenants t
                LEFT JOIN global_catalog.legal_entity_directory e ON e.tenant_id = t.id
                LEFT JOIN global_catalog.provisioning_operations o
                       ON o.id = e.provisioning_operation_id
               WHERE t.id = c.tenant_id
                 AND c.attached_by IN (t.provisioning_owner, o.requester_identity));

ALTER TABLE global_catalog.firm_audit DROP CONSTRAINT IF EXISTS firm_audit_action_check;
ALTER TABLE global_catalog.firm_audit
    ADD CONSTRAINT firm_audit_action_check CHECK (action IN (
        'FIRM_CREATED', 'LINK_CREATED', 'LINK_REVOKED', 'MEMBER_JOINED',
        'MEMBER_ROLE_CHANGED', 'MEMBER_REMOVED', 'CLIENT_ATTACHED',
        'CLIENT_CEILING_CHANGED', 'CLIENT_ENDED', 'STAFF_ASSIGNED',
        'STAFF_UNASSIGNED', 'OWNERSHIP_PASSED'));
