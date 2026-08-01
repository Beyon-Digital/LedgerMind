//! The GraphQL perimeter: the frozen contract, and who may cross it.
//!
//! The perimeter is split so that authorization is a thing that can be read and
//! tested on its own. [`guards`] owns *who may resolve a field*; [`types`],
//! [`query`], [`mutation`], and [`schema`] own *what the surface is*. Keeping the
//! first in its own module is what lets the guard precedence be verified without
//! a schema, a request, or a database — and it is why the guard property test
//! (task 4.4) can carry its own minimal schema and still be testing production
//! code.
//!
//! The frozen contract is `apps/api/corpus/schema.graphql`, the SDL captured from
//! the Legacy service. Every declaration in [`types`], [`query`], and
//! [`mutation`] is transcribed from it; [`schema`] assembles them into the one
//! schema the process serves and exports the SDL for comparison against it.
//!
//! [`pending`] holds the placeholders for the resolver bodies that arrive in
//! later tasks. It exists as its own module because "not implemented yet" needs
//! to be one recognizable thing rather than fifteen improvised ones.

pub mod guards;
pub mod mutation;
pub mod pending;
pub mod query;
pub mod scalars;
pub mod schema;
pub mod types;

pub use schema::{
    FinopsSchema, MUTATION_OPERATIONS, QUERY_OPERATIONS, ROOT_MUTATION_TYPE, ROOT_QUERY_TYPE,
    RootMutation, RootQuery, build_schema, sdl,
};
