-- Invitations that carry a custom role, and the log of what an owner did with
-- roles and keys. Every statement can run again.
ALTER TABLE global_catalog.workspace_invite_links
    ADD COLUMN IF NOT EXISTS custom_role_id UUID REFERENCES global_catalog.workspace_roles (id);

ALTER TABLE global_catalog.membership_audit
    DROP CONSTRAINT IF EXISTS membership_audit_action_check;
ALTER TABLE global_catalog.membership_audit
    ADD CONSTRAINT membership_audit_action_check CHECK (action IN (
        'INVITE_CREATED', 'INVITE_REVOKED', 'INVITE_ACCEPTED',
        'MEMBER_ROLE_CHANGED', 'MEMBER_ENDED',
        'ROLE_CREATED', 'ROLE_CHANGED', 'ROLE_ARCHIVED',
        'API_KEY_CREATED', 'API_KEY_REVOKED'));
