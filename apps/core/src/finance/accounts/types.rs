//! Payload types for the account-master write surface.

/// Insert-or-update spec for one `chart_of_accounts` row — the same
/// contract the retired v1 route accepted
/// (`accounting::service::AccountSpec`): number/name/type required on
/// every call, `is_active` optional (insert defaults `TRUE`, update
/// preserves the stored flag when absent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountUpsertSpec {
    pub account_number: String,
    pub account_name: String,
    pub account_type: String,
    pub is_active: Option<bool>,
}
