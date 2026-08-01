//! Honest placeholders for the resolvers that land in later tasks.
//!
//! # Why a placeholder is a GraphQL error and not a default value
//!
//! The schema of task 4.5 is the whole frozen surface; the bodies behind it are
//! tasks 4.7 (reads), 4.9 (commands), 4.11 (the document URL), and phase 5 (the
//! copilot). Something has to stand in between, and there are only two honest
//! options: refuse, or answer. Answering is not available — an `AccountBalance`
//! with a made-up `balance`, or an empty `entries` list with `totalCount: 0`,
//! is indistinguishable to `apps/web` from a real answer about a real tenant,
//! and a finance client that renders a fabricated balance has been *lied to*,
//! not merely under-served.
//!
//! So every unimplemented field refuses, and the refusal names the task that
//! will implement it. [`PENDING`] is deliberately **not** one of the three
//! frozen codes (`UNAUTHENTICATED`, `FORBIDDEN`, `BAD_USER_INPUT`, Requirement
//! 2.6): a client — or a golden-corpus comparison — must be able to tell "not
//! built yet" from every verdict the Legacy service could actually emit, and
//! reusing a frozen code would make the placeholder look like a real denial.
//!
//! The guards still run first. A request that is unauthenticated, pointed at the
//! wrong tenant, or missing a scope is denied with its frozen code and never
//! reaches a placeholder, so installing the executor makes the authorization
//! perimeter live even while the bodies behind it are pending.

use async_graphql::{Error, ErrorExtensions};

/// The `extensions.code` every placeholder carries.
///
/// Distinct from every frozen code by construction — see the module note.
pub const PENDING: &str = "UNIMPLEMENTED";

/// The extension key naming the operation that is pending.
pub const OPERATION_KEY: &str = "operation";

/// The extension key naming the spec task that will implement it.
pub const PENDING_TASK_KEY: &str = "pendingTask";

/// Builds the error an unimplemented `operation` returns.
///
/// Takes the frozen operation name and the task number as data rather than
/// baking a message per call site, so every placeholder is worded identically
/// and each one says which task to look at.
#[must_use]
pub fn pending_error(operation: &str, task: &str) -> Error {
    let operation = operation.to_owned();
    let task = task.to_owned();

    Error::new(format!(
        "{operation} is declared but not implemented yet; \
         it is delivered by unified-rust-backend task {task}"
    ))
    .extend_with(move |_, extensions| {
        extensions.set(super::guards::CODE_KEY, PENDING);
        extensions.set(OPERATION_KEY, operation.clone());
        extensions.set(PENDING_TASK_KEY, task.clone());
    })
}

/// Returns the pending error as a resolver result of any shape.
///
/// The `T` is free because the error carries no data: a placeholder for a
/// `LedgerResult` and one for a `Vec<AccountBalance>` are the same refusal.
pub fn pending<T>(operation: &str, task: &str) -> async_graphql::Result<T> {
    Err(pending_error(operation, task))
}

#[cfg(test)]
mod tests {
    use async_graphql::Value;

    use super::*;
    use crate::graphql::guards::{BAD_USER_INPUT, CODE_KEY, FORBIDDEN, UNAUTHENTICATED};

    fn extension(error: &Error, key: &str) -> Option<Value> {
        error
            .extensions
            .as_ref()
            .and_then(|extensions| extensions.get(key))
            .cloned()
    }

    #[test]
    fn a_placeholder_names_its_operation_and_its_task() {
        let error = pending_error("getAccountBalances", "4.7");

        assert!(error.message.contains("getAccountBalances"), "{error:?}");
        assert!(error.message.contains("4.7"), "{error:?}");
        assert_eq!(
            extension(&error, OPERATION_KEY),
            Some(Value::String("getAccountBalances".to_owned()))
        );
        assert_eq!(
            extension(&error, PENDING_TASK_KEY),
            Some(Value::String("4.7".to_owned()))
        );
    }

    /// The point of the code: a pending field must never be mistakable for a
    /// verdict the Legacy service could emit.
    #[test]
    fn the_pending_code_is_none_of_the_frozen_codes() {
        assert_eq!(
            extension(&pending_error("copilotChat", "5.6"), CODE_KEY),
            Some(Value::String(PENDING.to_owned()))
        );
        assert_ne!(PENDING, UNAUTHENTICATED);
        assert_ne!(PENDING, FORBIDDEN);
        assert_ne!(PENDING, BAD_USER_INPUT);
    }

    #[test]
    fn the_typed_helper_is_always_an_error() {
        let result: async_graphql::Result<i32> = pending("getTransactionLedger", "4.7");

        assert!(result.is_err());
    }
}
