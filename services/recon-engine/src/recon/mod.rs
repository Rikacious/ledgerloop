//! Reconciliation: match imported orders, settlement lines and bank rows, and raise
//! exceptions for everything that doesn't add up.
//!
//! - [`model`]: plain input and output types (no database types).
//! - [`rules`]: contract terms and tolerances.
//! - [`matcher`]: the algorithm, a pure function.
//! - [`subset`]: exact subset-sum (meet-in-the-middle) for many-to-one matching.
//! - [`store`]: runs in Postgres (load a snapshot, run the matcher, write the results).

pub mod matcher;
pub mod model;
pub mod rules;
pub mod store;
pub mod subset;

pub use matcher::reconcile;
