//! The schema's constraints are the last line of defence behind the parsers: these tests
//! check that Postgres itself rejects data that would corrupt reconciliation.

use sqlx::PgPool;

async fn new_import(pool: &PgPool, kind: &str, account: Option<&str>) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO imports (kind, file_name, file_sha256, account_ref)
         VALUES ($1, 'test.csv', sha256(random()::text::bytea), $2)
         RETURNING id",
    )
    .bind(kind)
    .bind(account)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Returns the name of the constraint a failed statement violated.
fn violated(err: sqlx::Error) -> String {
    err.as_database_error()
        .and_then(|e| e.constraint())
        .expect("expected a constraint violation")
        .to_owned()
}

#[sqlx::test]
async fn same_file_twice_violates_the_file_hash_key(pool: PgPool) {
    let insert = "INSERT INTO imports (kind, file_name, file_sha256)
                  VALUES ('orders', 'a.csv', sha256('same bytes'))";
    sqlx::query(insert).execute(&pool).await.unwrap();
    let err = sqlx::query(insert).execute(&pool).await.unwrap_err();
    assert_eq!(violated(err), "imports_kind_file_sha256_key");
}

#[sqlx::test]
async fn bank_imports_need_an_account(pool: PgPool) {
    let err = sqlx::query(
        "INSERT INTO imports (kind, file_name, file_sha256) VALUES ('bank', 'b.csv', sha256('x'))",
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(violated(err), "imports_account_ref_only_for_bank");
}

#[sqlx::test]
async fn settlement_net_must_equal_gross_minus_fee_minus_gst(pool: PgPool) {
    let import_id = new_import(&pool, "settlements", None).await;
    let insert = |net: i64| {
        sqlx::query(
            "INSERT INTO settlement_lines (txn_id, txn_type, payment_id, order_ref, settlement_id,
                 settled_on, txn_at, method, gross_paise, fee_paise, gst_paise, net_paise, import_id)
             VALUES ('pay_1', 'payment', 'pay_1', 'ORD-1', 'setl_1', '2026-11-04',
                 '2026-11-02T08:35:11Z', 'card', 149900, 2998, 540, $1, $2)",
        )
        .bind(net)
        .bind(import_id)
    };
    let err = insert(146_363).execute(&pool).await.unwrap_err();
    assert_eq!(violated(err), "settlement_lines_net_arithmetic");
    insert(146_362).execute(&pool).await.unwrap();
}

#[sqlx::test]
async fn bank_row_must_have_exactly_one_side(pool: PgPool) {
    let import_id = new_import(&pool, "bank", Some("ACC-1")).await;
    let err = sqlx::query(
        "INSERT INTO bank_transactions (account_ref, row_fingerprint, txn_date, value_date,
             narration, debit_paise, credit_paise, balance_paise, import_id)
         VALUES ('ACC-1', sha256('r'), '2026-11-03', '2026-11-03', 'x', 100, 100, 0, $1)",
    )
    .bind(import_id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(violated(err), "bank_transactions_one_side");
}

async fn new_run(pool: &PgPool) -> i64 {
    sqlx::query_scalar("INSERT INTO recon_runs (as_of) VALUES ('2026-12-01') RETURNING id")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Inserts one order and one payment line; returns their surrogate ids.
async fn order_and_line(pool: &PgPool, n: u32) -> (i64, i64) {
    let orders = new_import(pool, "orders", None).await;
    let settlements = new_import(pool, "settlements", None).await;
    let order: i64 = sqlx::query_scalar(
        "INSERT INTO orders (order_id, created_at, business_date, customer_ref, amount_paise,
             payment_method, payment_id, status, refunded_paise, import_id)
         VALUES ('ORD-' || $1, now(), current_date, 'C', 1000, 'upi', 'pay_' || $1, 'paid', 0, $2)
         RETURNING id",
    )
    .bind(n.to_string())
    .bind(orders)
    .fetch_one(pool)
    .await
    .unwrap();
    let line: i64 = sqlx::query_scalar(
        "INSERT INTO settlement_lines (txn_id, txn_type, payment_id, order_ref, settlement_id,
             settled_on, txn_at, method, gross_paise, fee_paise, gst_paise, net_paise, import_id)
         VALUES ('pay_' || $1, 'payment', 'pay_' || $1, 'ORD-' || $1, 'setl_1', current_date,
             now(), 'upi', 1000, 0, 0, 1000, $2)
         RETURNING id",
    )
    .bind(n.to_string())
    .bind(settlements)
    .fetch_one(pool)
    .await
    .unwrap();
    (order, line)
}

#[sqlx::test]
async fn a_settlement_line_matches_at_most_one_order_per_run(pool: PgPool) {
    let run = new_run(&pool).await;
    let (order_1, line) = order_and_line(&pool, 1).await;
    let (order_2, _) = order_and_line(&pool, 2).await;
    let insert = |order: i64| {
        sqlx::query(
            "INSERT INTO order_settlement_matches (run_id, order_id, settlement_line_id, method)
             VALUES ($1, $2, $3, 'payment_id')",
        )
        .bind(run)
        .bind(order)
        .bind(line)
    };
    insert(order_1).execute(&pool).await.unwrap();
    let err = insert(order_2).execute(&pool).await.unwrap_err();
    assert_eq!(violated(err), "order_settlement_matches_run_line_key");

    // A different run may match the same pair again (snapshot per run).
    let run_2 = new_run(&pool).await;
    sqlx::query(
        "INSERT INTO order_settlement_matches (run_id, order_id, settlement_line_id, method)
         VALUES ($1, $2, $3, 'payment_id')",
    )
    .bind(run_2)
    .bind(order_1)
    .bind(line)
    .execute(&pool)
    .await
    .unwrap();
}

#[sqlx::test]
async fn exception_delta_cannot_be_negative_and_keys_are_unique_per_run(pool: PgPool) {
    let run = new_run(&pool).await;
    let insert = |delta: i64| {
        sqlx::query(
            "INSERT INTO exceptions (run_id, kind, severity, delta_paise, exception_key, detail)
             VALUES ($1, 'excess_fee', 'low', $2, 'excess_fee:pay_1', 'test')",
        )
        .bind(run)
        .bind(delta)
    };
    let err = insert(-1).execute(&pool).await.unwrap_err();
    assert_eq!(violated(err), "exceptions_delta_paise_check");
    insert(1).execute(&pool).await.unwrap();
    let err = insert(1).execute(&pool).await.unwrap_err();
    assert_eq!(violated(err), "exceptions_run_key");
}

#[sqlx::test]
async fn only_many_to_one_matches_may_share_a_bank_row(pool: PgPool) {
    let run = new_run(&pool).await;
    let bank_import = new_import(&pool, "bank", Some("ACC-1")).await;
    let row: i64 = sqlx::query_scalar(
        "INSERT INTO bank_transactions (account_ref, txn_date, value_date, narration, ref_no,
             debit_paise, credit_paise, balance_paise, row_fingerprint, import_id)
         VALUES ('ACC-1', current_date, current_date, 'NEFT CR-DEMOPG', NULL, 0, 3000, 3000,
             sha256('row'::bytea), $1)
         RETURNING id",
    )
    .bind(bank_import)
    .fetch_one(&pool)
    .await
    .unwrap();
    let insert = |settlement_id: &'static str, method: &'static str| {
        sqlx::query(
            "INSERT INTO batch_bank_matches (run_id, settlement_id, bank_transaction_id, method,
                 batch_net_paise, bank_amount_paise)
             VALUES ($1, $2, $3, $4, 1000, 3000)",
        )
        .bind(run)
        .bind(settlement_id)
        .bind(row)
        .bind(method)
    };
    // A sweep: one row pays two batches.
    insert("setl_a", "subset_sum").execute(&pool).await.unwrap();
    insert("setl_b", "subset_sum").execute(&pool).await.unwrap();
    // A one-to-one method may use the row once ...
    insert("setl_c", "utr").execute(&pool).await.unwrap();
    // ... but not twice.
    let err = insert("setl_d", "amount_window")
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(violated(err), "batch_bank_matches_run_bank_row_single_key");
    let err = insert("setl_e", "greedy").execute(&pool).await.unwrap_err();
    assert_eq!(violated(err), "batch_bank_matches_method_check");
}

#[sqlx::test]
async fn a_run_is_finished_exactly_when_it_is_not_running(pool: PgPool) {
    let err = sqlx::query(
        "INSERT INTO recon_runs (as_of, status, finished_at) VALUES (current_date, 'running', now())",
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(violated(err), "recon_runs_finished_when_done");

    let err = sqlx::query(
        "INSERT INTO recon_runs (as_of, status, finished_at) VALUES (current_date, 'failed', now())",
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(violated(err), "recon_runs_error_only_when_failed");
}

#[sqlx::test]
async fn refunds_cannot_exceed_the_order(pool: PgPool) {
    let import_id = new_import(&pool, "orders", None).await;
    let err = sqlx::query(
        "INSERT INTO orders (order_id, created_at, business_date, customer_ref, amount_paise,
             payment_method, payment_id, status, refunded_paise, import_id)
         VALUES ('ORD-1', now(), current_date, 'C', 1000, 'upi', 'pay_1', 'refunded', 1001, $1)",
    )
    .bind(import_id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(violated(err), "orders_refund_within_amount");
}

/// Decision 23: the per-order match rows (about one per order) carry no foreign keys; their
/// references to the run, orders and settlement lines hold by construction (J-006).
#[sqlx::test]
async fn order_matches_have_no_foreign_keys(pool: PgPool) {
    let fks: Vec<String> = sqlx::query_scalar(
        "SELECT conname::text FROM pg_constraint
         WHERE conrelid = 'order_settlement_matches'::regclass AND contype = 'f'
         ORDER BY conname",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(fks.is_empty(), "{fks:?}");
}

/// Decision 24: machine identifiers compare as bytes, not with the locale-aware database
/// collation, which made their unique indexes ~5x slower to insert into (J-009).
#[sqlx::test]
async fn natural_keys_use_the_byte_collation(pool: PgPool) {
    let columns: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text, collation_name::text
         FROM information_schema.columns
         WHERE table_schema = 'public'
           AND (table_name, column_name) IN (('orders', 'order_id'),
                ('settlement_lines', 'txn_id'), ('bank_transactions', 'account_ref'),
                ('exceptions', 'exception_key'), ('exception_states', 'exception_key'),
                ('exception_events', 'exception_key'), ('payables', 'supplier_gstin'),
                ('payables', 'invoice_no'), ('payables', 'financial_year'))
         ORDER BY 1, 2",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(columns.len(), 9);
    for (table, column, collation) in columns {
        assert_eq!(collation.as_deref(), Some("C"), "{table}.{column}");
    }
}

/// Behind `POST /payables` validation, the table itself refuses a second payable for a bill
/// and the values the API would never send.
#[sqlx::test]
async fn payables_are_unique_per_bill_and_checked(pool: PgPool) {
    let insert = |gstin: &'static str, no: &'static str, paise: i64| {
        sqlx::query(
            "INSERT INTO payables (supplier_gstin, supplier_name, invoice_no, invoice_date,
                                   financial_year, total_paise, source_invoice_id)
             VALUES ($1, 'S', $2, '2026-10-17', '2026-27', $3, 1)",
        )
        .bind(gstin)
        .bind(no)
        .bind(paise)
    };
    insert("27AAPFU0939F1ZV", "INV-1", 100)
        .execute(&pool)
        .await
        .unwrap();
    let dup = insert("27AAPFU0939F1ZV", "INV-1", 200).execute(&pool).await;
    assert_eq!(violated(dup.unwrap_err()), "payables_bill_key");
    let negative = insert("27AAPFU0939F1ZV", "INV-2", -1).execute(&pool).await;
    assert_eq!(
        violated(negative.unwrap_err()),
        "payables_total_paise_check"
    );
    let lower = insert("27AAPFU0939F1ZV", "inv-3", 1).execute(&pool).await;
    assert_eq!(violated(lower.unwrap_err()), "payables_invoice_no_check");
    let gstin = insert("27AAPFU0939F1Z", "INV-4", 1).execute(&pool).await;
    assert_eq!(
        violated(gstin.unwrap_err()),
        "payables_supplier_gstin_check"
    );
    let taxable = sqlx::query(
        "INSERT INTO payables (supplier_gstin, supplier_name, invoice_no, invoice_date,
                               financial_year, total_paise, taxable_paise, source_invoice_id)
         VALUES ('27AAPFU0939F1ZV', 'S', 'INV-5', '2026-10-17', '2026-27', 100, 101, 1)",
    )
    .execute(&pool)
    .await;
    assert_eq!(
        violated(taxable.unwrap_err()),
        "payables_taxable_paise_check"
    );
}

/// Stage 5: a debit pays one payable per run unless the payment is combined, and a TDS match
/// must say which rate.
#[sqlx::test]
async fn payable_matches_share_a_debit_only_when_combined(pool: PgPool) {
    let run_id = new_run(&pool).await;
    let import = new_import(&pool, "bank", Some("ACC-PAY-01")).await;
    let bank_id: i64 = sqlx::query_scalar(
        "INSERT INTO bank_transactions (import_id, account_ref, txn_date, value_date,
             narration, debit_paise, balance_paise, row_fingerprint)
         VALUES ($1, 'ACC-PAY-01', '2026-10-20', '2026-10-20', 'NEFT DR-X', 300, 0,
                 sha256('debit'))
         RETURNING id",
    )
    .bind(import)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut payables = Vec::new();
    for no in ["P-1", "P-2", "P-3"] {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO payables (supplier_gstin, supplier_name, invoice_no, invoice_date,
                                   financial_year, total_paise, source_invoice_id)
             VALUES ('27AAPFU0939F1ZV', 'S', $1, '2026-10-17', '2026-27', 100, 1)
             RETURNING id",
        )
        .bind(no)
        .fetch_one(&pool)
        .await
        .unwrap();
        payables.push(id);
    }
    let pay = |payable: i64, method: &'static str, rate: Option<i32>| {
        sqlx::query(
            "INSERT INTO payable_matches (run_id, payable_id, bank_transaction_id, method,
                                          paid_paise, tds_rate_bp)
             VALUES ($1, $2, $3, $4, 300, $5)",
        )
        .bind(run_id)
        .bind(payable)
        .bind(bank_id)
        .bind(method)
        .bind(rate)
    };
    pay(payables[0], "combined", None)
        .execute(&pool)
        .await
        .unwrap();
    pay(payables[1], "combined", None)
        .execute(&pool)
        .await
        .unwrap();
    pay(payables[2], "amount", None)
        .execute(&pool)
        .await
        .unwrap();
    let second = pay(payables[2], "combined", None).execute(&pool).await;
    assert_eq!(
        violated(second.unwrap_err()),
        "payable_matches_run_payable_key"
    );
    sqlx::query("DELETE FROM payable_matches WHERE payable_id = $1")
        .bind(payables[2])
        .execute(&pool)
        .await
        .unwrap();
    let no_rate = pay(payables[2], "tds", None).execute(&pool).await;
    assert_eq!(
        violated(no_rate.unwrap_err()),
        "payable_matches_tds_method_has_rate"
    );
    pay(payables[2], "amount", None)
        .execute(&pool)
        .await
        .unwrap();
    // That debit is now used by one one-to-one match; a second one-to-one use is refused.
    let err = sqlx::query("UPDATE payable_matches SET method = 'reference' WHERE payable_id = $1")
        .bind(payables[1])
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(violated(err), "payable_matches_run_bank_row_single_key");
}
