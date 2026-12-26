//! What each platform operator may do. One table, read by the extractor every
//! admin route goes through ([`super::auth::AdminPrincipal`]), so no handler
//! can forget the check.
//!
//! Viewer < support < operator < owner; each includes the one before it. Reads
//! need viewer. A change route that [`CHANGES`] does not name is open to owners
//! only, and a test fails when the router has such a route.

use axum::http::{Method, StatusCode};
use serde_json::json;

use super::error::AdminError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Viewer,
    Support,
    Operator,
    Owner,
}

impl Role {
    pub const ALL: [Role; 4] = [Role::Viewer, Role::Support, Role::Operator, Role::Owner];

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Support => "support",
            Role::Operator => "operator",
            Role::Owner => "owner",
        }
    }

    pub fn parse(raw: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|role| role.as_str() == raw)
    }
}

/// The role each change route needs, by its path under `/api/v2/admin`.
pub const CHANGES: &[(&str, Role)] = &[
    ("/session/revoke", Role::Viewer),
    // Looking after people
    ("/users/{id}/deactivate", Role::Support),
    ("/users/{id}/activate", Role::Support),
    ("/users/{id}/sessions/revoke", Role::Support),
    // Running the platform
    ("/tenants/{id}/suspend", Role::Operator),
    ("/tenants/{id}/reactivate", Role::Operator),
    ("/tenants/{id}/subscription", Role::Operator),
    ("/tenants/{id}/subscription/cancel", Role::Operator),
    ("/users/{id}/credits", Role::Operator),
    ("/firms/{id}/credit-pool/adjust", Role::Operator),
    ("/firms/{id}/credit-pool/limits", Role::Operator),
    ("/plans", Role::Operator),
    ("/plans/{id}", Role::Operator),
    ("/plans/{id}/archive", Role::Operator),
    ("/plans/{id}/prices", Role::Operator),
    ("/plans/{id}/entitlements", Role::Operator),
    ("/prices/{id}/archive", Role::Operator),
    ("/ai/providers/{id}/test", Role::Operator),
    ("/ai/providers/{id}/models", Role::Operator),
    ("/ai/providers/{id}/models/refresh", Role::Operator),
    ("/ai/models/discover", Role::Operator),
    ("/ai/models/{id}", Role::Operator),
    ("/ai/models/{id}/publish", Role::Operator),
    ("/ai/models/{id}/hide", Role::Operator),
    ("/ai/models/{id}/restore", Role::Operator),
    ("/ai/models/{id}/prices", Role::Operator),
    ("/users/{id}/ai-access", Role::Operator),
    ("/moderation/items/{id}/open", Role::Operator),
    ("/moderation/items/{id}/resolve", Role::Operator),
    ("/moderation/items/{id}/notes", Role::Operator),
    // Who may do all this, and what holds the platform's own keys
    ("/ai/providers", Role::Owner),
    ("/ai/providers/{id}", Role::Owner),
    ("/ai/providers/{id}/set-default", Role::Owner),
    ("/settings/{key}", Role::Owner),
    ("/moderation/settings", Role::Owner),
    ("/admins", Role::Owner),
    ("/admins/{user_id}/revoke", Role::Owner),
];

/// The role a request needs. `route` is the matched route template under
/// `/api/v2/admin`, or `None` when it is not known.
pub fn required(method: &Method, route: Option<&str>) -> Role {
    if method == Method::GET || method == Method::HEAD {
        return Role::Viewer;
    }
    CHANGES
        .iter()
        .find(|(path, _)| Some(*path) == route)
        .map_or(Role::Owner, |(_, role)| *role)
}

/// Refuse a request the role may not make, naming the role that may.
pub fn check(role: Role, method: &Method, route: Option<&str>) -> Result<(), AdminError> {
    let needed = required(method, route);
    if role >= needed {
        Ok(())
    } else {
        Err(AdminError::Refused {
            status: StatusCode::FORBIDDEN,
            code: "FORBIDDEN",
            message: format!(
                "Your role is {}. This change needs {} or above; ask an owner.",
                role.as_str(),
                needed.as_str()
            ),
            details: json!({ "role": role.as_str(), "needed": needed.as_str() }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The change routes the router registers, read from its source: every
    /// `.route(` whose methods include one that is not GET.
    fn registered_changes() -> Vec<String> {
        include_str!("mod.rs")
            .split(".route(")
            .skip(1)
            .filter(|chunk| {
                ["post(", "put(", "patch(", "delete("]
                    .iter()
                    .any(|method| chunk.contains(method))
            })
            .filter_map(|chunk| {
                let start = chunk.find("path(\"")? + 6;
                let end = chunk[start..].find('"')?;
                Some(chunk[start..start + end].to_string())
            })
            .collect()
    }

    #[test]
    fn every_change_route_has_a_role_and_every_role_names_a_route() {
        let registered = registered_changes();
        assert!(registered.len() > 20, "{registered:?}");
        for route in &registered {
            assert!(
                CHANGES.iter().any(|(path, _)| path == route),
                "{route} is not in roles::CHANGES"
            );
        }
        for (path, _) in CHANGES {
            assert!(
                registered.iter().any(|route| route == path),
                "{path} is not a registered change route"
            );
        }
    }

    #[test]
    fn roles_round_trip_and_are_ordered() {
        for role in Role::ALL {
            assert_eq!(Role::parse(role.as_str()), Some(role));
        }
        assert_eq!(Role::parse("root"), None);
        assert!(Role::Viewer < Role::Support && Role::Operator < Role::Owner);
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Property 10: a role may make a change exactly when it is at or above
        /// the role the table names; every role may read; a route the table does
        /// not name is open to owners only.
        /// Validates: Requirements 8.2, 8.3, 8.4, 8.5
        #[test]
        fn property_10_a_role_may_do_what_the_table_says(
            role in prop::sample::select(Role::ALL.to_vec()),
            method in prop::sample::select(vec![
                Method::GET, Method::HEAD, Method::POST, Method::PUT, Method::PATCH, Method::DELETE,
            ]),
            known in prop::option::of(0..CHANGES.len()),
            other in "/[a-z]{1,12}(/[a-z]{1,12})?",
        ) {
            let route = known.map_or(other.as_str(), |index| CHANGES[index].0);
            let allowed = check(role, &method, Some(route)).is_ok();
            if method == Method::GET || method == Method::HEAD {
                prop_assert!(allowed);
            } else {
                let needed = CHANGES.iter().find(|(path, _)| *path == route).map(|(_, r)| *r);
                prop_assert_eq!(allowed, role >= needed.unwrap_or(Role::Owner));
                // Not knowing the route is never a way in.
                prop_assert_eq!(check(role, &method, None).is_ok(), role == Role::Owner);
            }
        }
    }
}
