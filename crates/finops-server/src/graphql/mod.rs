//! The GraphQL perimeter: guards now, types and schema in task 4.5.
//!
//! The perimeter is split so that authorization is a thing that can be read and
//! tested on its own. [`guards`] owns *who may resolve a field*; the schema will
//! own *what a field returns*. Keeping the first in its own module is what lets
//! the guard precedence be verified without a schema, a request, or a database.

pub mod guards;
