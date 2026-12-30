//! Read-only views of a run: its matches (`GET /matches`), a per-day summary
//! (`GET /reports/daily`) and whole-run totals for the dashboard (`GET /summary`).
//! DOCUMENTATION §8.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;
use sqlx::PgPool;

use super::rules::MAX_SETTLEMENT_LAG_DAYS;
use super::store::{self, KindTotal, RunSummary};
use super::workflow::UNRESOLVED;

/// An order and the payment line it was matched to.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct OrderMatchRow {
    /// `orders.id`; also the paging cursor for this type.
    pub id: i64,
    pub order_id: String,
    pub business_date: NaiveDate,
    pub amount_paise: i64,
    pub payment_id: String,
    pub method: String,
    pub txn_id: String,
    pub settlement_id: String,
    pub settled_on: NaiveDate,
    pub gross_paise: i64,
}

/// A settlement batch and the bank row that paid it. A sweep (§7.3) appears once per
/// batch, with the same `bank_transaction_id` and `bank_amount_paise`.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct BatchMatchRow {
    pub settlement_id: String,
    pub method: String,
    pub batch_net_paise: i64,
    pub bank_transaction_id: i64,
    pub value_date: NaiveDate,
    pub bank_ref: Option<String>,
    pub bank_amount_paise: i64,
}

/// A payable and the debit that paid it (stage 5, §7.10). A combined payment appears once
/// per payable, with the same `bank_transaction_id` and `paid_paise`.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct PayableMatchRow {
    /// `payables.id`; also the paging cursor for this type.
    pub payable_id: i64,
    pub supplier_gstin: String,
    pub supplier_name: String,
    pub invoice_no: String,
    pub invoice_date: NaiveDate,
    pub total_paise: i64,
    pub method: String,
    pub tds_rate_bp: Option<i32>,
    pub bank_transaction_id: i64,
    pub value_date: NaiveDate,
    pub bank_ref: Option<String>,
    pub paid_paise: i64,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum MatchRows {
    Order(Vec<OrderMatchRow>),
    Batch(Vec<BatchMatchRow>),
    Payable(Vec<PayableMatchRow>),
}

#[derive(Debug, Serialize)]
pub struct MatchPage {
    pub run_id: i64,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub matches: MatchRows,
    /// Pass as `after` to get the next page; `null` on the last page.
    pub next_after: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DateRange {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

/// Order matches of a run, by `orders.id`, optionally limited to business days in `dates`.
pub async fn order_matches(
    pool: &PgPool,
    run_id: i64,
    dates: DateRange,
    after: i64,
    limit: i64,
) -> Result<MatchPage, sqlx::Error> {
    let mut rows: Vec<OrderMatchRow> = sqlx::query_as(
        "SELECT m.order_id AS id, o.order_id, o.business_date, o.amount_paise, o.payment_id,
                m.method, l.txn_id, l.settlement_id, l.settled_on, l.gross_paise
         FROM order_settlement_matches m
         JOIN orders o ON o.id = m.order_id
         JOIN settlement_lines l ON l.id = m.settlement_line_id
         WHERE m.run_id = $1 AND m.order_id > $2
           AND ($3::date IS NULL OR o.business_date >= $3)
           AND ($4::date IS NULL OR o.business_date <= $4)
         ORDER BY m.order_id
         LIMIT $5",
    )
    .bind(run_id)
    .bind(after)
    .bind(dates.from)
    .bind(dates.to)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;
    let next_after = next_cursor(&mut rows, limit, |r| r.id.to_string());
    Ok(MatchPage {
        run_id,
        kind: "order",
        matches: MatchRows::Order(rows),
        next_after,
    })
}

/// Batch matches of a run, by `settlement_id`, optionally limited to bank value dates in
/// `dates`.
pub async fn batch_matches(
    pool: &PgPool,
    run_id: i64,
    dates: DateRange,
    after: &str,
    limit: i64,
) -> Result<MatchPage, sqlx::Error> {
    let mut rows: Vec<BatchMatchRow> = sqlx::query_as(
        "SELECT m.settlement_id, m.method, m.batch_net_paise, m.bank_transaction_id,
                b.value_date, b.ref_no AS bank_ref, m.bank_amount_paise
         FROM batch_bank_matches m
         JOIN bank_transactions b ON b.id = m.bank_transaction_id
         WHERE m.run_id = $1 AND m.settlement_id > $2
           AND ($3::date IS NULL OR b.value_date >= $3)
           AND ($4::date IS NULL OR b.value_date <= $4)
         ORDER BY m.settlement_id
         LIMIT $5",
    )
    .bind(run_id)
    .bind(after)
    .bind(dates.from)
    .bind(dates.to)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;
    let next_after = next_cursor(&mut rows, limit, |r| r.settlement_id.clone());
    Ok(MatchPage {
        run_id,
        kind: "batch",
        matches: MatchRows::Batch(rows),
        next_after,
    })
}

/// Payable matches of a run, by `payables.id`, optionally limited to bank value dates in
/// `dates`.
pub async fn payable_matches(
    pool: &PgPool,
    run_id: i64,
    dates: DateRange,
    after: i64,
    limit: i64,
) -> Result<MatchPage, sqlx::Error> {
    let mut rows: Vec<PayableMatchRow> = sqlx::query_as(
        "SELECT m.payable_id, p.supplier_gstin, p.supplier_name, p.invoice_no, p.invoice_date,
                p.total_paise, m.method, m.tds_rate_bp, m.bank_transaction_id, b.value_date,
                b.ref_no AS bank_ref, m.paid_paise
         FROM payable_matches m
         JOIN payables p ON p.id = m.payable_id
         JOIN bank_transactions b ON b.id = m.bank_transaction_id
         WHERE m.run_id = $1 AND m.payable_id > $2
           AND ($3::date IS NULL OR b.value_date >= $3)
           AND ($4::date IS NULL OR b.value_date <= $4)
         ORDER BY m.payable_id
         LIMIT $5",
    )
    .bind(run_id)
    .bind(after)
    .bind(dates.from)
    .bind(dates.to)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;
    let next_after = next_cursor(&mut rows, limit, |r| r.payable_id.to_string());
    Ok(MatchPage {
        run_id,
        kind: "payable",
        matches: MatchRows::Payable(rows),
        next_after,
    })
}

fn day(days: &mut BTreeMap<NaiveDate, Day>, date: NaiveDate) -> &mut Day {
    days.entry(date).or_insert_with(|| Day {
        date,
        ..Day::default()
    })
}

/// `rows` was fetched with `limit + 1`: trims it to `limit` and returns the cursor of the
/// last row kept if another page follows.
fn next_cursor<T>(rows: &mut Vec<T>, limit: i64, cursor: impl Fn(&T) -> String) -> Option<String> {
    let more = rows.len() as i64 > limit;
    rows.truncate(usize::try_from(limit).unwrap_or(0));
    if more { rows.last().map(cursor) } else { None }
}

#[derive(Debug, Default, Serialize)]
pub struct Matched {
    /// Paired automatically by the run (possibly with an exception such as a partial
    /// payment, which still needs a person to look at the amount).
    pub matched: i64,
    /// Orders: matched, or unmatched and past their T+3 grace period by the run's `as_of`.
    /// Orders still inside it can't be judged yet and are left out. Batches: every batch
    /// with a non-zero net.
    pub eligible: i64,
}

#[derive(Debug, Default, Serialize)]
pub struct Day {
    pub date: NaiveDate,
    pub orders: Matched,
    pub batches: Matched,
    /// (orders matched + batches matched) ÷ (orders eligible + batches eligible); `null`
    /// when nothing on this day is eligible.
    pub auto_match_rate: Option<f64>,
    /// ₹ in exceptions whose status is `open` or `in_review`.
    pub at_risk_paise: i64,
    pub at_risk_by_kind: BTreeMap<String, KindTotal>,
}

#[derive(Debug, Serialize)]
pub struct DailyReport {
    pub run_id: i64,
    pub as_of: NaiveDate,
    /// Oldest first.
    pub days: Vec<Day>,
}

/// One row per IST day: orders by business day, batches by settlement day, exceptions by
/// their `business_date` (§7.5). Orders and lines are read from the current tables, so an
/// import made after the run counts as unmatched until the next run.
pub async fn daily(
    pool: &PgPool,
    run_id: i64,
    dates: DateRange,
) -> Result<Option<DailyReport>, sqlx::Error> {
    let as_of: Option<NaiveDate> = sqlx::query_scalar("SELECT as_of FROM recon_runs WHERE id = $1")
        .bind(run_id)
        .fetch_optional(pool)
        .await?;
    let Some(as_of) = as_of else {
        return Ok(None);
    };
    let mut days: BTreeMap<NaiveDate, Day> = BTreeMap::new();

    let orders: Vec<(NaiveDate, i64, i64)> = sqlx::query_as(
        "SELECT o.business_date, count(m.order_id),
                count(*) FILTER (WHERE m.order_id IS NOT NULL
                                    OR o.business_date + $2::int <= $3)
         FROM orders o
         LEFT JOIN order_settlement_matches m ON m.order_id = o.id AND m.run_id = $1
         WHERE ($4::date IS NULL OR o.business_date >= $4)
           AND ($5::date IS NULL OR o.business_date <= $5)
         GROUP BY o.business_date",
    )
    .bind(run_id)
    .bind(MAX_SETTLEMENT_LAG_DAYS as i32)
    .bind(as_of)
    .bind(dates.from)
    .bind(dates.to)
    .fetch_all(pool)
    .await?;
    for (date, matched, eligible) in orders {
        day(&mut days, date).orders = Matched { matched, eligible };
    }

    let batches: Vec<(NaiveDate, i64, i64)> = sqlx::query_as(
        "WITH b AS (
             SELECT settlement_id, min(settled_on) AS settled_on
             FROM settlement_lines GROUP BY settlement_id HAVING sum(net_paise) <> 0)
         SELECT b.settled_on, count(m.settlement_id), count(*)
         FROM b
         LEFT JOIN batch_bank_matches m ON m.settlement_id = b.settlement_id AND m.run_id = $1
         WHERE ($2::date IS NULL OR b.settled_on >= $2)
           AND ($3::date IS NULL OR b.settled_on <= $3)
         GROUP BY b.settled_on",
    )
    .bind(run_id)
    .bind(dates.from)
    .bind(dates.to)
    .fetch_all(pool)
    .await?;
    for (date, matched, eligible) in batches {
        day(&mut days, date).batches = Matched { matched, eligible };
    }

    let at_risk: Vec<(NaiveDate, String, i64, i64)> = sqlx::query_as(
        "SELECT e.business_date, e.kind, count(*), sum(e.delta_paise)::int8
         FROM exceptions e
         LEFT JOIN exception_states s ON s.exception_key = e.exception_key
         WHERE e.run_id = $1 AND e.business_date IS NOT NULL
           AND coalesce(s.status, 'open') = ANY($2)
           AND ($3::date IS NULL OR e.business_date >= $3)
           AND ($4::date IS NULL OR e.business_date <= $4)
         GROUP BY e.business_date, e.kind",
    )
    .bind(run_id)
    .bind(&UNRESOLVED[..])
    .bind(dates.from)
    .bind(dates.to)
    .fetch_all(pool)
    .await?;
    for (date, kind, count, delta_paise) in at_risk {
        let d = day(&mut days, date);
        d.at_risk_paise += delta_paise;
        d.at_risk_by_kind
            .insert(kind, KindTotal { count, delta_paise });
    }

    let days = days
        .into_values()
        .map(|mut d| {
            let eligible = d.orders.eligible + d.batches.eligible;
            let matched = d.orders.matched + d.batches.matched;
            d.auto_match_rate = if eligible > 0 {
                Some(matched as f64 / eligible as f64)
            } else {
                None
            };
            d
        })
        .collect();
    Ok(Some(DailyReport {
        run_id,
        as_of,
        days,
    }))
}

/// Exceptions of one kind in one workflow status.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct KindStatusTotal {
    pub kind: String,
    pub status: String,
    pub count: i64,
    pub delta_paise: i64,
}

#[derive(Debug, Serialize)]
pub struct MatchRates {
    /// Same definitions as the daily report, summed over every day.
    pub orders: Matched,
    pub batches: Matched,
    /// Payables: matched to a bank debit, out of every payable the run saw.
    pub payables: Matched,
}

#[derive(Debug, Default, Serialize)]
pub struct AtRisk {
    pub count: i64,
    pub delta_paise: i64,
    pub by_kind: BTreeMap<String, KindTotal>,
}

/// Whole-run totals: what a dashboard shows first. Rates are sent as integer pairs so the
/// API never rounds; the client divides.
#[derive(Debug, Serialize)]
pub struct Summary {
    pub run: RunSummary,
    pub match_rate: MatchRates,
    /// Every exception of the run by kind and current workflow status, including those with
    /// no business date, which the daily report can't place on a day.
    pub exceptions: Vec<KindStatusTotal>,
    /// The `open` and `in_review` part of `exceptions`: what is still at stake.
    pub at_risk: AtRisk,
}

/// `None` if the run doesn't exist.
pub async fn summary(pool: &PgPool, run_id: i64) -> Result<Option<Summary>, sqlx::Error> {
    let Some(run) = store::get_run(pool, run_id).await? else {
        return Ok(None);
    };
    let Some(daily) = daily(pool, run_id, DateRange::default()).await? else {
        return Ok(None);
    };
    let mut orders = Matched::default();
    let mut batches = Matched::default();
    for d in &daily.days {
        orders.matched += d.orders.matched;
        orders.eligible += d.orders.eligible;
        batches.matched += d.batches.matched;
        batches.eligible += d.batches.eligible;
    }
    let payables = Matched {
        matched: i64::from(run.payables_matched),
        eligible: i64::from(run.payables_matched) + i64::from(run.payables_unmatched),
    };

    let exceptions: Vec<KindStatusTotal> = sqlx::query_as::<_, (String, String, i64, i64)>(
        "SELECT e.kind, coalesce(s.status, 'open') AS status, count(*),
                coalesce(sum(e.delta_paise), 0)::int8
         FROM exceptions e
         LEFT JOIN exception_states s ON s.exception_key = e.exception_key
         WHERE e.run_id = $1
         GROUP BY 1, 2
         ORDER BY 1, 2",
    )
    .bind(run_id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|(kind, status, count, delta_paise)| KindStatusTotal {
        kind,
        status,
        count,
        delta_paise,
    })
    .collect();

    let mut at_risk = AtRisk::default();
    for e in exceptions
        .iter()
        .filter(|e| UNRESOLVED.contains(&e.status.as_str()))
    {
        at_risk.count += e.count;
        at_risk.delta_paise += e.delta_paise;
        let k = at_risk.by_kind.entry(e.kind.clone()).or_insert(KindTotal {
            count: 0,
            delta_paise: 0,
        });
        k.count += e.count;
        k.delta_paise += e.delta_paise;
    }

    Ok(Some(Summary {
        run,
        match_rate: MatchRates {
            orders,
            batches,
            payables,
        },
        exceptions,
        at_risk,
    }))
}
