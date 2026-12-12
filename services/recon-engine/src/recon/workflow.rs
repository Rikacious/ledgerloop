//! Exception workflow (DOCUMENTATION §7.5): a status per stable `exception_key`, changed with
//! `PATCH /exceptions/{id}`, with an append-only event history.
//!
//! The status belongs to the *key*, not to one run's exception row (decision 20). Every run
//! writes new exception rows, but the same problem gets the same key, so "resolved" in one
//! run is still "resolved" in the next without anything being copied.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use super::store::{StoredException, exception_select};

pub const STATUSES: [&str; 4] = ["open", "in_review", "resolved", "ignored"];

/// Statuses that still need a person: what `GET /reports/daily` counts as ₹ at risk.
pub const UNRESOLVED: [&str; 2] = ["open", "in_review"];

pub fn check_status(status: &str) -> Result<(), String> {
    if STATUSES.contains(&status) {
        Ok(())
    } else {
        Err(format!(
            "unknown status {status:?}; expected one of {}",
            STATUSES.join(", ")
        ))
    }
}

/// Body of `PATCH /exceptions/{id}`. Every field is optional, but at least one of status,
/// assignee and note is needed. An empty `assignee` clears it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub status: Option<String>,
    pub assignee: Option<String>,
    pub note: Option<String>,
    /// Who is making the change, recorded as the event's actor. The route replaces it with
    /// the `X-Reviewer` header when the dashboard's proxy sends one.
    pub reviewer: Option<String>,
}

/// Longest reviewer name accepted.
const MAX_REVIEWER: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum WorkflowError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Event {
    pub id: i64,
    pub from_status: String,
    pub to_status: String,
    pub assignee: Option<String>,
    pub note: Option<String>,
    /// Who made the change; null for older events and for calls that named nobody.
    pub actor: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct History {
    pub exception_key: String,
    /// Oldest first.
    pub events: Vec<Event>,
}

/// Applies `change` to the state of exception `id`'s key and records an event, in one
/// transaction. Returns the exception with its new status.
pub async fn update(
    pool: &PgPool,
    id: i64,
    change: Change,
) -> Result<StoredException, WorkflowError> {
    if change.status.is_none() && change.assignee.is_none() && change.note.is_none() {
        return Err(WorkflowError::Invalid(
            "nothing to change: give status, assignee or note".into(),
        ));
    }
    if let Some(status) = &change.status {
        check_status(status).map_err(WorkflowError::Invalid)?;
    }
    let actor = match change.reviewer.as_deref().map(str::trim) {
        None => None,
        Some("") => return Err(WorkflowError::Invalid("reviewer is empty".into())),
        Some(r) if r.chars().count() > MAX_REVIEWER => {
            return Err(WorkflowError::Invalid(format!(
                "reviewer is longer than {MAX_REVIEWER} characters"
            )));
        }
        Some(r) => Some(r.to_owned()),
    };

    let mut tx = pool.begin().await?;
    let key: String = sqlx::query_scalar("SELECT exception_key FROM exceptions WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| WorkflowError::NotFound(format!("exception {id} not found")))?;

    // Create the state row if this key has none ("open"), then lock it. Two concurrent
    // changes to one key are serialised here, so each event's from_status is the status
    // the previous change left, never a stale read.
    sqlx::query("INSERT INTO exception_states (exception_key) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(&key)
        .execute(&mut *tx)
        .await?;
    let (from, old_assignee): (String, Option<String>) = sqlx::query_as(
        "SELECT status, assignee FROM exception_states WHERE exception_key = $1 FOR UPDATE",
    )
    .bind(&key)
    .fetch_one(&mut *tx)
    .await?;

    let to = change.status.unwrap_or_else(|| from.clone());
    let assignee = match change.assignee {
        None => old_assignee,
        Some(a) if a.trim().is_empty() => None,
        Some(a) => Some(a),
    };
    sqlx::query(
        "UPDATE exception_states SET status = $2, assignee = $3, updated_at = clock_timestamp()
         WHERE exception_key = $1",
    )
    .bind(&key)
    .bind(&to)
    .bind(&assignee)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO exception_events (exception_key, from_status, to_status, assignee, note, actor)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&key)
    .bind(&from)
    .bind(&to)
    .bind(&assignee)
    .bind(&change.note)
    .bind(&actor)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    get(pool, id)
        .await?
        .ok_or_else(|| WorkflowError::NotFound(format!("exception {id} not found")))
}

pub async fn get(pool: &PgPool, id: i64) -> Result<Option<StoredException>, sqlx::Error> {
    sqlx::query_as(concat!(exception_select!(), "WHERE e.id = $1"))
        .bind(id)
        .fetch_optional(pool)
        .await
}

/// The event history of exception `id`'s key: changes made through any run's exception
/// with the same key.
pub async fn history(pool: &PgPool, id: i64) -> Result<Option<History>, sqlx::Error> {
    let key: Option<String> =
        sqlx::query_scalar("SELECT exception_key FROM exceptions WHERE id = $1")
            .bind(id)
            .fetch_optional(pool)
            .await?;
    let Some(exception_key) = key else {
        return Ok(None);
    };
    let events = sqlx::query_as(
        "SELECT id, from_status, to_status, assignee, note, actor, created_at
         FROM exception_events WHERE exception_key = $1 ORDER BY id",
    )
    .bind(&exception_key)
    .fetch_all(pool)
    .await?;
    Ok(Some(History {
        exception_key,
        events,
    }))
}
