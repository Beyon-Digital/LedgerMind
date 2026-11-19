//! The email-in decision: which workspace a message is for, and whether its
//! attachments may be registered there. Pure. The connector runs
//! [`candidates`] and then [`verdict`] per route, exactly as [`plan`] does;
//! the property test drives [`plan`] with an oracle for "is From an ACTIVE
//! sender of this entity". What the connector feeds `verdict` instead (the
//! route and sender rows it reads for that one entity) is proven against
//! real Postgres, including a sender verified only by another entity of the
//! same workspace (`finance_inbound_email.rs`).
//!
//! A message is delivered to every entity whose route token it was addressed
//! to, and to no other. In each one it is accepted only when that route is
//! ACTIVE, the message was read whole, its single From address is an ACTIVE
//! verified sender of THAT entity, the provider's authentication passed and
//! aligned with From, and at least one attachment is a usable document.

use uuid::Uuid;

use super::auth::AuthOutcome;

/// One route row as the connector loaded it: the workspace it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRow {
    pub tenant_id: Uuid,
    pub entity_id: Uuid,
    pub token: String,
    pub active: bool,
}

/// Why a routed message was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    RouteRetired,
    MessageTooLarge,
    FromInvalid,
    SenderUnverified,
    Auth(&'static str),
    NoUsableAttachment,
}

impl RejectReason {
    /// The audit row's error code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::RouteRetired => "ROUTE_RETIRED",
            Self::MessageTooLarge => "MESSAGE_TOO_LARGE",
            Self::FromInvalid => "FROM_INVALID",
            Self::SenderUnverified => "SENDER_UNVERIFIED",
            Self::Auth(code) => code,
            Self::NoUsableAttachment => "NO_USABLE_ATTACHMENT",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Accept,
    Reject(RejectReason),
}

/// The inputs `decide` reads, for one message and one route.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    pub route_active: bool,
    pub truncated: bool,
    pub from_present: bool,
    /// The From address is an ACTIVE sender of the route's entity.
    pub sender_active: bool,
    pub auth: &'a AuthOutcome,
    pub usable_attachments: usize,
}

/// Accept or refuse one routed message. The first failing check names the
/// reason, in the order a person would fix them.
pub fn decide(i: Inputs<'_>) -> Verdict {
    let reason = if !i.route_active {
        RejectReason::RouteRetired
    } else if i.truncated {
        RejectReason::MessageTooLarge
    } else if !i.from_present {
        RejectReason::FromInvalid
    } else if !i.sender_active {
        RejectReason::SenderUnverified
    } else if let AuthOutcome::Fail(f) = i.auth {
        RejectReason::Auth(f.code())
    } else if i.usable_attachments == 0 {
        RejectReason::NoUsableAttachment
    } else {
        return Verdict::Accept;
    };
    Verdict::Reject(reason)
}

/// The routes a message reaches: each token it was addressed to that maps to
/// exactly one known route, one route per entity (its ACTIVE one when the
/// message was sent to both an old and the current address). A token found
/// in more than one workspace (never minted twice; a collision would be a
/// bug) reaches none of them.
pub fn candidates<'a>(tokens: &[String], routes: &'a [RouteRow]) -> Vec<&'a RouteRow> {
    let mut out: Vec<&'a RouteRow> = Vec::new();
    for token in tokens {
        let mut matching = routes.iter().filter(|r| &r.token == token);
        let (Some(only), None) = (matching.next(), matching.next()) else {
            continue;
        };
        match out.iter_mut().find(|r| r.entity_id == only.entity_id) {
            Some(seen) if !seen.active && only.active => *seen = only,
            Some(_) => {}
            None => out.push(only),
        }
    }
    out
}

/// One routed outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub tenant_id: Uuid,
    pub entity_id: Uuid,
    pub verdict: Verdict,
}

/// What the connector does with a message: [`candidates`] then [`decide`] per
/// route, with `sender_active(entity, from)` answering from that entity's own
/// sender list.
pub struct MessageView<'a> {
    pub tokens: &'a [String],
    pub from: Option<&'a str>,
    pub auth: &'a AuthOutcome,
    pub truncated: bool,
    pub usable_attachments: usize,
}

pub fn plan(
    mail: &MessageView<'_>,
    routes: &[RouteRow],
    sender_active: impl Fn(Uuid, &str) -> bool,
) -> Vec<Delivery> {
    candidates(mail.tokens, routes)
        .into_iter()
        .map(|route| Delivery {
            tenant_id: route.tenant_id,
            entity_id: route.entity_id,
            verdict: verdict(
                mail,
                route.active,
                mail.from
                    .is_some_and(|from| sender_active(route.entity_id, from)),
            ),
        })
        .collect()
}

/// The verdict for one message at one routed entity, given whether that
/// entity's route is ACTIVE and whether From is one of ITS ACTIVE senders.
pub fn verdict(mail: &MessageView<'_>, route_active: bool, sender_active: bool) -> Verdict {
    decide(Inputs {
        route_active,
        truncated: mail.truncated,
        from_present: mail.from.is_some(),
        sender_active: mail.from.is_some() && sender_active,
        auth: mail.auth,
        usable_attachments: mail.usable_attachments,
    })
}

#[cfg(test)]
mod tests {
    use super::super::auth::{AuthFailure, AuthMethod};
    use super::*;
    use proptest::prelude::*;
    use std::collections::BTreeSet;

    fn config() -> ProptestConfig {
        ProptestConfig::with_cases(256)
    }

    const TENANTS: [u128; 2] = [0xA0, 0xB0];
    const ENTITIES: [u128; 4] = [0xA1, 0xA2, 0xB1, 0xB2];
    const SENDERS: [&str; 3] = ["ap@vendor.com", "billing@other.org", "x@attacker.io"];

    fn tenant_of(entity: u128) -> Uuid {
        Uuid::from_u128(TENANTS[(entity >> 4) as usize - 0xA])
    }

    fn token(n: usize) -> String {
        format!("{n:032x}")
    }

    fn auth_of(n: u8) -> AuthOutcome {
        match n % 5 {
            0 => AuthOutcome::Pass {
                method: AuthMethod::Dkim,
                domain: "vendor.com".into(),
            },
            1 => AuthOutcome::Pass {
                method: AuthMethod::Spf,
                domain: "other.org".into(),
            },
            2 => AuthOutcome::Fail(AuthFailure::NotAligned),
            3 => AuthOutcome::Fail(AuthFailure::Untrusted),
            _ => AuthOutcome::Fail(AuthFailure::NoResults),
        }
    }

    prop_compose! {
        /// A random workspace universe: each entity has 0..=2 routes (one
        /// possibly active, the rest retired) and its own sender list.
        fn universe()(
            routes in proptest::collection::vec((0usize..4, 0usize..8, any::<bool>()), 0..8),
            senders in proptest::collection::btree_set((0usize..4, 0usize..3), 0..8),
        ) -> (Vec<RouteRow>, BTreeSet<(Uuid, String)>) {
            let mut rows: Vec<RouteRow> = Vec::new();
            for (e, t, active) in routes {
                let entity = ENTITIES[e];
                let tok = token(t);
                if rows.iter().any(|r| r.token == tok) {
                    continue; // tokens are unique per deployment
                }
                let active = active && !rows.iter().any(|r| r.entity_id == Uuid::from_u128(entity) && r.active);
                rows.push(RouteRow {
                    tenant_id: tenant_of(entity),
                    entity_id: Uuid::from_u128(entity),
                    token: tok,
                    active,
                });
            }
            let senders = senders
                .into_iter()
                .map(|(e, s)| (Uuid::from_u128(ENTITIES[e]), SENDERS[s].to_string()))
                .collect();
            (rows, senders)
        }
    }

    proptest! {
        #![proptest_config(config())]

        /// Property 4.5a: a document is registered for entity E iff the
        /// message was addressed to E's ACTIVE route token, its From address
        /// is an ACTIVE verified sender of E, the provider's authentication
        /// passed aligned, and it carries a usable attachment; it is never
        /// registered into any entity whose token it was not addressed to.
        /// Validates: Requirements 4.5.
        #[test]
        fn property_4_5a_registered_iff_routed_verified_and_authenticated(
            (routes, senders) in universe(),
            tokens in proptest::collection::vec(0usize..10, 0..4),
            from in proptest::option::of(0usize..3),
            auth in any::<u8>(),
            truncated in any::<bool>(),
            usable in 0usize..3,
        ) {
            let tokens: Vec<String> = tokens.into_iter().map(token).collect();
            let from = from.map(|s| SENDERS[s].to_string());
            let auth = auth_of(auth);
            let view = MessageView {
                tokens: &tokens,
                from: from.as_deref(),
                auth: &auth,
                truncated,
                usable_attachments: usable,
            };
            let deliveries = plan(&view, &routes, |entity, addr| {
                senders.contains(&(entity, addr.to_string()))
            });

            // Never into an entity the message was not addressed to.
            for d in &deliveries {
                let route = routes
                    .iter()
                    .find(|r| r.entity_id == d.entity_id && tokens.contains(&r.token));
                prop_assert!(route.is_some(), "delivered to an unaddressed entity");
                prop_assert_eq!(route.unwrap().tenant_id, d.tenant_id);
            }

            // Accepted exactly where the oracle says so.
            let accepted: BTreeSet<Uuid> = deliveries
                .iter()
                .filter(|d| d.verdict == Verdict::Accept)
                .map(|d| d.entity_id)
                .collect();
            let expected: BTreeSet<Uuid> = routes
                .iter()
                .filter(|r| r.active && tokens.contains(&r.token))
                .filter(|r| {
                    from.as_ref()
                        .is_some_and(|f| senders.contains(&(r.entity_id, f.clone())))
                })
                .filter(|_| auth.passed() && !truncated && usable > 0)
                .map(|r| r.entity_id)
                .collect();
            prop_assert_eq!(accepted, expected);

            // Each entity is decided at most once per message.
            let distinct: BTreeSet<Uuid> = deliveries.iter().map(|d| d.entity_id).collect();
            prop_assert_eq!(distinct.len(), deliveries.len());
        }
    }

    #[test]
    fn the_first_failing_check_names_the_reason() {
        let pass = AuthOutcome::Pass {
            method: AuthMethod::Dkim,
            domain: "vendor.com".into(),
        };
        let base = Inputs {
            route_active: true,
            truncated: false,
            from_present: true,
            sender_active: true,
            auth: &pass,
            usable_attachments: 1,
        };
        assert_eq!(decide(base), Verdict::Accept);
        let fail = AuthOutcome::Fail(AuthFailure::NotAligned);
        let cases = [
            (
                Inputs {
                    route_active: false,
                    sender_active: false,
                    ..base
                },
                "ROUTE_RETIRED",
            ),
            (
                Inputs {
                    truncated: true,
                    ..base
                },
                "MESSAGE_TOO_LARGE",
            ),
            (
                Inputs {
                    from_present: false,
                    ..base
                },
                "FROM_INVALID",
            ),
            (
                Inputs {
                    sender_active: false,
                    auth: &fail,
                    ..base
                },
                "SENDER_UNVERIFIED",
            ),
            (
                Inputs {
                    auth: &fail,
                    ..base
                },
                "AUTH_NOT_ALIGNED",
            ),
            (
                Inputs {
                    usable_attachments: 0,
                    ..base
                },
                "NO_USABLE_ATTACHMENT",
            ),
        ];
        for (inputs, code) in cases {
            match decide(inputs) {
                Verdict::Reject(r) => assert_eq!(r.code(), code),
                Verdict::Accept => panic!("{code} was accepted"),
            }
        }
    }

    #[test]
    fn a_token_in_two_workspaces_reaches_neither() {
        let t = token(1);
        let routes = vec![
            RouteRow {
                tenant_id: Uuid::from_u128(1),
                entity_id: Uuid::from_u128(11),
                token: t.clone(),
                active: true,
            },
            RouteRow {
                tenant_id: Uuid::from_u128(2),
                entity_id: Uuid::from_u128(21),
                token: t.clone(),
                active: true,
            },
        ];
        assert!(candidates(&[t], &routes).is_empty());
    }
}
