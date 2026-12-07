//! Reconciliation: match imported orders, settlement lines and bank rows, and raise
//! exceptions for everything that doesn't add up.
//!
//! - [`model`]: plain input and output types (no database types).
//! - [`rules`]: contract terms and tolerances.
//! - [`matcher`]: the algorithm, a pure function.

pub mod matcher;
pub mod model;
pub mod rules;

pub use matcher::reconcile;
