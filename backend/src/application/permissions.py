from __future__ import annotations

PERMISSION_MANIFEST: list[tuple[str, str, str]] = [
    # (module, action, description)
    ("ledger", "read", "View ledger entries"),
    ("ledger", "write", "Create/edit ledger entries"),
    ("ledger", "void", "Void ledger entries"),
    ("invoices", "read", "View invoices"),
    ("invoices", "create", "Create invoices"),
    ("invoices", "send", "Send invoices"),
    ("invoices", "write_off", "Write off invoices"),
    ("payroll", "read", "View payroll"),
    ("payroll", "create", "Create payroll runs"),
    ("payroll", "process", "Process payroll"),
    ("payroll", "approve", "Approve payroll"),
    ("payroll", "pay", "Mark payroll as paid"),
    ("inventory", "read", "View inventory"),
    ("inventory", "receive", "Receive inventory"),
    ("inventory", "issue", "Issue inventory"),
    ("reconciliation", "read", "View reconciliation"),
    ("reconciliation", "connect", "Connect bank accounts"),
    ("reconciliation", "match", "Match transactions"),
    ("reports", "read", "View reports"),
    ("tax", "read", "View tax filings"),
    ("tax", "prepare", "Prepare tax filings"),
    ("tax", "approve", "Approve tax filings"),
    ("tax", "submit", "Submit tax filings"),
    ("copilot", "chat", "Use AI chat"),
    ("copilot", "suggestions", "View AI suggestions"),
    ("copilot", "approve", "Approve AI suggestions"),
    ("audit", "read", "View audit log"),
    ("billing", "read", "View billing"),
    ("billing", "manage", "Manage billing"),
    ("org", "read", "View organisation"),
    ("org", "manage", "Manage organisation settings"),
    ("org", "members", "Manage members"),
    ("org", "roles", "Manage roles"),
    ("entity", "read", "View entities"),
    ("entity", "manage", "Manage entities"),
]

# Role preset definitions: map preset_name -> list of (module, action)
ROLE_PRESET_PERMISSIONS: dict[str, list[tuple[str, str]]] = {
    "org_admin": [(m, a) for m, a, _ in PERMISSION_MANIFEST],  # all permissions
    "entity_controller": [
        ("ledger", "read"), ("ledger", "write"), ("ledger", "void"),
        ("invoices", "read"), ("invoices", "create"), ("invoices", "send"), ("invoices", "write_off"),
        ("payroll", "read"), ("payroll", "create"), ("payroll", "process"),
        ("inventory", "read"), ("inventory", "receive"), ("inventory", "issue"),
        ("reconciliation", "read"), ("reconciliation", "connect"), ("reconciliation", "match"),
        ("reports", "read"), ("tax", "read"), ("tax", "prepare"),
        ("copilot", "chat"), ("copilot", "suggestions"),
        ("entity", "read"), ("entity", "manage"),
    ],
    "team_accountant": [
        ("ledger", "read"), ("ledger", "write"),
        ("invoices", "read"), ("invoices", "create"), ("invoices", "send"),
        ("payroll", "read"), ("payroll", "create"),
        ("inventory", "read"), ("inventory", "receive"),
        ("reconciliation", "read"), ("reconciliation", "match"),
        ("reports", "read"), ("tax", "read"), ("tax", "prepare"),
        ("copilot", "chat"), ("copilot", "suggestions"),
        ("entity", "read"),
    ],
    "team_viewer": [
        ("ledger", "read"), ("invoices", "read"), ("payroll", "read"),
        ("inventory", "read"), ("reconciliation", "read"), ("reports", "read"),
        ("tax", "read"), ("copilot", "chat"), ("entity", "read"),
    ],
    "audit_reader": [
        ("audit", "read"), ("ledger", "read"), ("reports", "read"),
    ],
}
