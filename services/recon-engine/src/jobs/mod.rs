//! Background jobs (DOCUMENTATION §7.6): a Postgres-backed queue and the worker loop.
//!
//! - [`queue`]: enqueue, claim (`FOR UPDATE SKIP LOCKED`), heartbeat, complete, fail with
//!   backoff, and reaping jobs whose last attempt's lease expired.
//! - [`worker`]: the loop a `worker` (or `all`) process runs, and the job handlers.
//!
//! The same binary is the API and the worker; `ROLE` picks which (decision 19).

pub mod queue;
pub mod worker;
