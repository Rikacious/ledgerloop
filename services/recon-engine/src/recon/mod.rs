//! Reconciliation: match imported orders, settlement lines and bank rows, and raise
//! exceptions for everything that doesn't add up.
//!
//! - [`model`]: plain input and output types (no database types).
//! - [`rules`]: contract terms and tolerances.
//! - [`matcher`]: the algorithm, a pure function.
//! - [`payable_match`]: Stage 5, approved payables ↔ bank debits (a rule cascade).
//! - [`subset`]: exact subset-sum (meet-in-the-middle) for many-to-one matching.
//! - [`store`]: runs in Postgres (load a snapshot, run the matcher, write the results).
//! - [`workflow`]: exception status and history, per stable exception key.
//! - [`reports`]: a run's matches and the daily report.

pub mod matcher;
pub mod model;
pub mod payable_match;
pub mod reports;
pub mod rules;
pub mod store;
pub mod subset;
pub mod workflow;

pub use matcher::reconcile;
