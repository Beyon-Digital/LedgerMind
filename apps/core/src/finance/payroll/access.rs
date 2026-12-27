//! Who may use payroll, and from where (requirement 14.1): a person who holds
//! the capability, in the app itself. The assistant works as the person it helps
//! and so holds whatever they hold; its channel is what keeps it out.

use crate::finance::authorization::{RequestChannel, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::principal::require_user_principal;
use crate::finance::documents_out;

/// The first statement of every payroll command and read.
pub fn require(ctx: &ResolvedExecutionContext, capability: &str) -> Result<(), CommandError> {
    require_user_principal(ctx)?;
    match ctx.channel() {
        RequestChannel::Rest | RequestChannel::Local => documents_out::require(ctx, capability),
        RequestChannel::Graphql | RequestChannel::Mcp | RequestChannel::Worker => {
            Err(CommandError::forbidden("person_required"))
        }
    }
}

/// Whether this caller may see what people are paid.
pub fn may_see(ctx: &ResolvedExecutionContext) -> bool {
    require(ctx, crate::finance::authorization::capability::PAYROLL_READ).is_ok()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use uuid::Uuid;

    use super::*;
    use crate::finance::authorization::roles::ALL_CAPABILITIES;
    use crate::finance::authorization::{capability, Principal, ResolvedRoute};

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

        /// Property 27: for any principal, channel and set of capabilities,
        /// payroll is open exactly to a person in the app who holds the
        /// capability.
        /// Validates: Requirements 14.1, 14.2
        #[test]
        fn property_27_only_a_person_with_the_capability_in_the_app(
            person in any::<bool>(),
            channel in prop_oneof![
                Just(RequestChannel::Rest), Just(RequestChannel::Local),
                Just(RequestChannel::Graphql), Just(RequestChannel::Mcp),
                Just(RequestChannel::Worker),
            ],
            held in proptest::sample::subsequence(ALL_CAPABILITIES.to_vec(), 0..=ALL_CAPABILITIES.len()),
            asked in prop_oneof![
                Just(capability::PAYROLL_READ), Just(capability::PAYROLL_PREPARE),
                Just(capability::PAYROLL_APPROVE), Just(capability::PAYROLL_MANAGE),
            ],
        ) {
            let id = Uuid::from_u128(7);
            let ctx = ResolvedExecutionContext::new(
                if person { Principal::User(id) } else { Principal::ServicePrincipal(id) },
                id, id, id, id,
                "COMPANY_OWNER".to_string(),
                vec![],
                held.iter().map(|c| c.to_string()).collect(),
                None,
                ResolvedRoute::PoolSchema("tenant_x".into()),
                None,
                None,
                1,
                channel,
            );
            let in_the_app = matches!(channel, RequestChannel::Rest | RequestChannel::Local);
            let open = person && in_the_app && held.contains(&asked);
            prop_assert_eq!(require(&ctx, asked).is_ok(), open);
            prop_assert_eq!(
                may_see(&ctx),
                person && in_the_app && held.contains(&capability::PAYROLL_READ)
            );
        }
    }
}
